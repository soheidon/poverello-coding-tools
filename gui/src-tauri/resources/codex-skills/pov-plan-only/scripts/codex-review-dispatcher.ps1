<#
.SYNOPSIS
    Poverello Codex Workflow Skills - Multi-Reviewer Dispatcher Helper.
.DESCRIPTION
    Dispatches fixed read-only reviewers (codex, gemini, deepseek) against a synthesized
    snapshot directory in parallel. Enforces Windows Job Object confinement (CREATE_SUSPENDED
    -> AssignProcessToJobObject -> ResumeThread), strict pipe handle inheritance controls,
    refusal of unverified Gemini sandbox environments (UNAVAILABLE), positional task dispatch
    for DeepSeek Harness, process-tree termination on timeout/cancel, stdout capping (1 MiB),
    and strictly discards stderr reasoning text.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$SnapshotDir,

    [Parameter(Mandatory = $false)]
    [string]$TargetDigest = "",

    [Parameter(Mandatory = $true)]
    [AllowEmptyCollection()]
    [string[]]$Reviewers,

    [Parameter(Mandatory = $false)]
    [int]$TimeoutSeconds = 300,

    [Parameter(Mandatory = $false)]
    [string]$ReviewPrompt = "Review the plan and implementation in this workspace against approved specifications. Do not modify files or execute stateful commands.",

    [Parameter(Mandatory = $false)]
    [string]$SettingsFile = "",

    [Parameter(Mandatory = $false)]
    [string]$DeepSeekModel = "deepseek-flash",

    [Parameter(Mandatory = $false)]
    [string]$DeepSeekEffort = "high",

    [Parameter(Mandatory = $false)]
    [string]$GeminiModel = "",

    [Parameter(Mandatory = $false)]
    [string]$AntigravityCliModel = "",

    [Parameter(Mandatory = $false)]
    [string]$AntigravityCliEffort = ""
)

$ErrorActionPreference = "Stop"

# 1. Parameter & Path Validations
if (-not (Test-Path -LiteralPath $SnapshotDir -PathType Container)) {
    $errObj = @{
        error = "Snapshot directory does not exist or is not a directory: $SnapshotDir"
        results = @()
    }
    $errObj | ConvertTo-Json -Compress
    exit 1
}

# Verify snapshot path and any contained item is not a symlink / reparse point
$dirItem = Get-Item -LiteralPath $SnapshotDir -Force
if (($dirItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
    $errObj = @{
        error = "Snapshot directory is a reparse point or symbolic link: $SnapshotDir"
        results = @()
    }
    $errObj | ConvertTo-Json -Compress
    exit 1
}

$reparseChildren = Get-ChildItem -LiteralPath $SnapshotDir -Recurse -Force -ErrorAction SilentlyContinue | Where-Object {
    ($_.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0
}
if ($reparseChildren -and $reparseChildren.Count -gt 0) {
    $firstOffender = $reparseChildren[0].FullName
    $errObj = @{
        error = "Snapshot directory contains reparse point or symbolic link: $firstOffender"
        results = @()
    }
    $errObj | ConvertTo-Json -Compress
    exit 1
}

# In v0.26.2+, Codex is the working agent and cannot be dispatched as an external reviewer.
# External reviewers: gemini, deepseek, antigravity_cli (dev-only, fail-closed).
$validReviewerIds = @("gemini", "deepseek", "antigravity_cli")
$targetReviewers = @()
foreach ($r in $Reviewers) {
    if ([string]::IsNullOrWhiteSpace($r) -or $r.Trim() -eq "@()") {
        continue
    }
    $rClean = $r.Trim().ToLowerInvariant()
    if ($rClean -eq "codex") {
        $errObj = @{
            error = "Invalid reviewer ID: 'codex'. Codex is the working agent and cannot be dispatched as an external reviewer."
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }
    if ($validReviewerIds -notcontains $rClean) {
        $errObj = @{
            error = "Invalid reviewer ID: '$r'. Allowed: $($validReviewerIds -join ', ')"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }
    if ($targetReviewers -notcontains $rClean) {
        $targetReviewers += $rClean
    }
}

# Check settings file for review_mode, unconfirmed migration, schema version, and configuration
$resolvedSettingsPath = $SettingsFile
if ([string]::IsNullOrWhiteSpace($resolvedSettingsPath)) {
    $codexHome = $env:CODEX_HOME
    if ([string]::IsNullOrWhiteSpace($codexHome) -and -not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        $codexHome = Join-Path $env:USERPROFILE ".codex"
    }
    if (-not [string]::IsNullOrWhiteSpace($codexHome)) {
        $candidate = Join-Path $codexHome "pov-review-settings.json"
        if (Test-Path -LiteralPath $candidate -PathType Leaf) {
            $resolvedSettingsPath = $candidate
        }
    }
}

if (-not [string]::IsNullOrWhiteSpace($resolvedSettingsPath)) {
    if (-not (Test-Path -LiteralPath $resolvedSettingsPath -PathType Leaf)) {
        $errObj = @{
            error = "Settings file does not exist: $resolvedSettingsPath"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    $settingsRaw = $null
    try {
        $settingsRaw = Get-Content -LiteralPath $resolvedSettingsPath -Raw -ErrorAction Stop
    } catch {
        $errObj = @{
            error = "Failed to read settings file: $_"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    if ([string]::IsNullOrWhiteSpace($settingsRaw)) {
        $errObj = @{
            error = "Settings file is empty: $resolvedSettingsPath"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    $settingsJson = $null
    try {
        $settingsJson = $settingsRaw | ConvertFrom-Json -ErrorAction Stop
    } catch {
        $errObj = @{
            error = "Failed to parse settings file as JSON: $_"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    if (-not $settingsJson.schema_version -or $settingsJson.schema_version -notin @(4, 5, 6)) {
        $errObj = @{
            error = "Unsupported review settings schema version $($settingsJson.schema_version) (expected 4, 5, or 6). Please update settings in GUI before dispatching."
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    if ($settingsJson.unconfirmed_migration -eq $true) {
        $errObj = @{
            error = "External review cannot be launched: review settings were migrated from an older version and have unconfirmed changes. Please review and save settings in GUI before dispatching."
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }

    # If review_mode is codex_self_only or none, external review is not to be executed by dispatcher
    if ($settingsJson.review_mode -in @("codex_self_only", "none")) {
        $outObj = @{
            status = "REVIEW_SKIPPED"
            mode = $settingsJson.review_mode
            results = @()
        }
        $outObj | ConvertTo-Json -Compress
        exit 0
    }

    if ($settingsJson.gemini -and -not [string]::IsNullOrWhiteSpace($settingsJson.gemini.model)) {
        $GeminiModel = $settingsJson.gemini.model
    }
    if ($settingsJson.deepseek) {
        if (-not [string]::IsNullOrWhiteSpace($settingsJson.deepseek.model)) {
            $DeepSeekModel = $settingsJson.deepseek.model
        }
        if (-not [string]::IsNullOrWhiteSpace($settingsJson.deepseek.reasoning_effort)) {
            $DeepSeekEffort = $settingsJson.deepseek.reasoning_effort
        }
    }
}

$allowedDshModels = @("deepseek-flash", "deepseek-v4-pro")
$allowedDshEfforts = @("low", "high", "max")
if ($targetReviewers -contains "deepseek") {
    if (-not [string]::IsNullOrWhiteSpace($DeepSeekModel) -and ($allowedDshModels -notcontains $DeepSeekModel)) {
        $errObj = @{
            error = "Unsupported DeepSeek model: '$DeepSeekModel'. Allowed: $($allowedDshModels -join ', ')"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }
    if (-not [string]::IsNullOrWhiteSpace($DeepSeekEffort) -and ($allowedDshEfforts -notcontains $DeepSeekEffort)) {
        $errObj = @{
            error = "Unsupported DeepSeek reasoning effort: '$DeepSeekEffort'. Allowed: $($allowedDshEfforts -join ', ')"
            results = @()
        }
        $errObj | ConvertTo-Json -Compress
        exit 1
    }
}

if ($targetReviewers.Count -eq 0) {
    $outObj = @{
        status = "REVIEW_SKIPPED"
        results = @()
    }
    $outObj | ConvertTo-Json -Compress
    exit 0
}

# 2. Define Windows Job Object Process Runner in C#
$csharpRunnerSource = @'
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

public class PoverelloJobExecutionResult {
    public int ExitCode;
    public string Stdout;
    public bool HasStderr;
    public bool TimedOut;
    public bool IsTruncated;
    public string Error;
    public bool DescendantsVerifiedExited;
}

public static class PoverelloProcessJobRunner {
    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION {
        public IntPtr hProcess;
        public IntPtr hThread;
        public int dwProcessId;
        public int dwThreadId;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct STARTUPINFO {
        public int cb;
        public string lpReserved;
        public string lpDesktop;
        public string lpTitle;
        public int dwX;
        public int dwY;
        public int dwXSize;
        public int dwYSize;
        public int dwXCountChars;
        public int dwYCountChars;
        public int dwFillAttribute;
        public int dwFlags;
        public short wShowWindow;
        public short cbReserved2;
        public IntPtr lpReserved2;
        public IntPtr hStdInput;
        public IntPtr hStdOutput;
        public IntPtr hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct SECURITY_ATTRIBUTES {
        public int nLength;
        public IntPtr lpSecurityDescriptor;
        public bool bInheritHandle;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_BASIC_LIMIT_INFORMATION {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct IO_COUNTERS {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryLimit;
        public UIntPtr PeakJobMemoryLimit;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct JOBOBJECT_BASIC_ACCOUNTING_INFORMATION {
        public long TotalUserTime;
        public long TotalKernelTime;
        public long ThisPeriodTotalUserTime;
        public long ThisPeriodTotalKernelTime;
        public uint TotalPageFaultCount;
        public uint TotalProcesses;
        public uint ActiveProcesses;
        public uint TotalTerminatedProcesses;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct WINTRUST_FILE_INFO {
        public uint cbStruct;
        [MarshalAs(UnmanagedType.LPWStr)]
        public string pcwszFilePath;
        public IntPtr hFile;
        public IntPtr pgKnownSubject;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct WINTRUST_DATA {
        public uint cbStruct;
        public IntPtr pPolicyCallbackData;
        public IntPtr pSIPClientData;
        public uint dwUIChoice;
        public uint fdwRevocationChecks;
        public uint dwUnionChoice;
        public IntPtr pFile;
        public uint dwStateAction;
        public IntPtr hWVTStateData;
        public IntPtr pwszURLReference;
        public uint dwProvFlags;
        public uint dwUIContext;
        public IntPtr pSignatureSettings;
    }

    [DllImport("wintrust.dll", ExactSpelling = true, SetLastError = false, CharSet = CharSet.Unicode)]
    static extern int WinVerifyTrust(IntPtr hwnd, [MarshalAs(UnmanagedType.LPStruct)] Guid pgActionID, ref WINTRUST_DATA pWVTData);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateJobObject(IntPtr lpJobAttributes, string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool SetInformationJobObject(IntPtr hJob, int JobObjectInfoClass, IntPtr lpJobObjectInfo, uint cbJobObjectInfoLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool QueryInformationJobObject(IntPtr hJob, int JobObjectInfoClass, IntPtr lpJobObjectInfo, uint cbJobObjectInfoLength, out uint lpReturnLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool TerminateJobObject(IntPtr hJob, uint uExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool CreatePipe(out IntPtr hReadPipe, out IntPtr hWritePipe, ref SECURITY_ATTRIBUTES lpPipeAttributes, int nSize);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool SetHandleInformation(IntPtr hObject, uint dwMask, uint dwFlags);

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool CreateProcess(
        string lpApplicationName,
        string lpCommandLine,
        ref SECURITY_ATTRIBUTES lpProcessAttributes,
        ref SECURITY_ATTRIBUTES lpThreadAttributes,
        bool bInheritHandles,
        uint dwCreationFlags,
        IntPtr lpEnvironment,
        string lpCurrentDirectory,
        ref STARTUPINFO lpStartupInfo,
        out PROCESS_INFORMATION lpProcessInformation
    );

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint ResumeThread(IntPtr hThread);

    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr hHandle, uint dwMilliseconds);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool GetExitCodeProcess(IntPtr hProcess, out int lpExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool TerminateProcess(IntPtr hProcess, uint uExitCode);

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool CloseHandle(IntPtr hObject);

    const int JobObjectBasicAccountingInformation = 1;
    const int JobObjectExtendedLimitInformation = 9;
    const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000;
    const uint CREATE_SUSPENDED = 0x00000004;
    const uint CREATE_NO_WINDOW = 0x08000000;
    const int STARTF_USESTDHANDLES = 0x00000100;
    const uint HANDLE_FLAG_INHERIT = 0x00000001;
    const uint WAIT_OBJECT_0 = 0x00000000;
    const uint WAIT_TIMEOUT = 0x00000102;

    private static bool VerifyAuthenticodeSignature(string filePath, IntPtr fileHandle, out string error) {
        error = null;
        var winTrustActionGenericVerifyV2 = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE");
        var fileInfo = new WINTRUST_FILE_INFO();
        fileInfo.cbStruct = (uint)Marshal.SizeOf(typeof(WINTRUST_FILE_INFO));
        fileInfo.pcwszFilePath = filePath;
        fileInfo.hFile = fileHandle;
        fileInfo.pgKnownSubject = IntPtr.Zero;

        IntPtr pFileInfo = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(WINTRUST_FILE_INFO)));
        try {
            Marshal.StructureToPtr(fileInfo, pFileInfo, false);
            var wvtData = new WINTRUST_DATA();
            wvtData.cbStruct = (uint)Marshal.SizeOf(typeof(WINTRUST_DATA));
            wvtData.dwUIChoice = 2; // WTD_UI_NONE
            wvtData.fdwRevocationChecks = 0; // WTD_REVOKE_NONE (offline-safe)
            wvtData.dwUnionChoice = 1; // WTD_CHOICE_FILE
            wvtData.pFile = pFileInfo;
            wvtData.dwStateAction = 1; // WTD_STATEACTION_VERIFY
            wvtData.dwProvFlags = 0x00000010; // WTD_CACHE_ONLY_URL_RETRIEVAL (no network in preflight)

            int status = WinVerifyTrust(IntPtr.Zero, winTrustActionGenericVerifyV2, ref wvtData);
            wvtData.dwStateAction = 2; // WTD_STATEACTION_CLOSE
            WinVerifyTrust(IntPtr.Zero, winTrustActionGenericVerifyV2, ref wvtData);

            if (status != 0) {
                error = "Authenticode signature verification failed (status=0x" + status.ToString("X8") + ")";
                return false;
            }
            return true;
        } finally {
            Marshal.FreeHGlobal(pFileInfo);
        }
    }

    private static bool WaitJobEmpty(IntPtr hJob, int timeoutMs) {
        var deadline = DateTime.UtcNow.AddMilliseconds(timeoutMs);
        int size = Marshal.SizeOf(typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION));
        IntPtr pInfo = Marshal.AllocHGlobal(size);
        try {
            while (true) {
                uint retLen;
                if (QueryInformationJobObject(hJob, JobObjectBasicAccountingInformation, pInfo, (uint)size, out retLen)) {
                    var acct = (JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)Marshal.PtrToStructure(pInfo, typeof(JOBOBJECT_BASIC_ACCOUNTING_INFORMATION));
                    if (acct.ActiveProcesses == 0) {
                        return true;
                    }
                }
                if (DateTime.UtcNow >= deadline) {
                    return false;
                }
                Thread.Sleep(25);
            }
        } finally {
            Marshal.FreeHGlobal(pInfo);
        }
    }

    private static string EscapeArg(string arg) {
        if (string.IsNullOrEmpty(arg)) return "\"\"";
        if (!arg.Contains(" ") && !arg.Contains("\t") && !arg.Contains("\"")) return arg;
        return "\"" + arg.Replace("\\", "\\\\").Replace("\"", "\\\"") + "\"";
    }

    public static PoverelloJobExecutionResult RunProcessInJob(string appPath, string[] args, string workingDirectory, int timeoutSeconds, int maxStdoutBytes) {
        return RunProcessInJob(appPath, args, workingDirectory, timeoutSeconds, maxStdoutBytes, null, null, false);
    }

    public static PoverelloJobExecutionResult RunProcessInJob(string appPath, string[] args, string workingDirectory, int timeoutSeconds, int maxStdoutBytes, string stdinText, string expectedSha256, bool requireSignature) {
        var res = new PoverelloJobExecutionResult {
            ExitCode = -1,
            Stdout = "",
            HasStderr = false,
            TimedOut = false,
            IsTruncated = false,
            Error = null,
            DescendantsVerifiedExited = false
        };

        FileStream lockedExeStream = null;
        IntPtr hJob = IntPtr.Zero;
        try {
            if (!string.IsNullOrEmpty(expectedSha256) || requireSignature) {
                try {
                    // Hold FileShare.Read across verification -> CreateProcess to prevent concurrent write/delete/rename TOCTOU.
                    lockedExeStream = new FileStream(appPath, FileMode.Open, FileAccess.Read, FileShare.Read);
                } catch (Exception ex) {
                    res.Error = "Failed to lock executable for verification: " + ex.Message;
                    return res;
                }

                if (!string.IsNullOrEmpty(expectedSha256)) {
                    using (var sha = SHA256.Create()) {
                        byte[] hashBytes = sha.ComputeHash(lockedExeStream);
                        string actualSha = BitConverter.ToString(hashBytes).Replace("-", "").ToLowerInvariant();
                        if (!string.Equals(actualSha, expectedSha256.Trim().ToLowerInvariant(), StringComparison.Ordinal)) {
                            res.Error = "Executable SHA-256 mismatch before launch";
                            return res;
                        }
                    }
                    lockedExeStream.Position = 0;
                }

                if (requireSignature) {
                    string sigErr;
                    if (!VerifyAuthenticodeSignature(appPath, lockedExeStream.SafeFileHandle.DangerousGetHandle(), out sigErr)) {
                        res.Error = sigErr;
                        return res;
                    }
                }
            }

            hJob = CreateJobObject(IntPtr.Zero, null);
            if (hJob == IntPtr.Zero) {
                res.Error = "CreateJobObject failed: " + Marshal.GetLastWin32Error();
                return res;
            }

            var extInfo = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
            extInfo.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            int length = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
            IntPtr pInfo = Marshal.AllocHGlobal(length);
            try {
                Marshal.StructureToPtr(extInfo, pInfo, false);
                if (!SetInformationJobObject(hJob, JobObjectExtendedLimitInformation, pInfo, (uint)length)) {
                    res.Error = "SetInformationJobObject failed: " + Marshal.GetLastWin32Error();
                    return res;
                }
            } finally {
                Marshal.FreeHGlobal(pInfo);
            }

            var sa = new SECURITY_ATTRIBUTES();
            sa.nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES));
            sa.bInheritHandle = true;

            IntPtr hOutRead, hOutWrite;
            if (!CreatePipe(out hOutRead, out hOutWrite, ref sa, 0)) {
                res.Error = "CreatePipe (stdout) failed: " + Marshal.GetLastWin32Error();
                return res;
            }
            // Ensure parent read pipe handle is NOT inherited by child
            SetHandleInformation(hOutRead, HANDLE_FLAG_INHERIT, 0);

            IntPtr hErrRead, hErrWrite;
            if (!CreatePipe(out hErrRead, out hErrWrite, ref sa, 0)) {
                CloseHandle(hOutRead);
                CloseHandle(hOutWrite);
                res.Error = "CreatePipe (stderr) failed: " + Marshal.GetLastWin32Error();
                return res;
            }
            // Ensure parent read pipe handle is NOT inherited by child
            SetHandleInformation(hErrRead, HANDLE_FLAG_INHERIT, 0);

            IntPtr hInRead = IntPtr.Zero, hInWrite = IntPtr.Zero;
            if (stdinText != null) {
                if (!CreatePipe(out hInRead, out hInWrite, ref sa, 0)) {
                    CloseHandle(hOutRead);
                    CloseHandle(hOutWrite);
                    CloseHandle(hErrRead);
                    CloseHandle(hErrWrite);
                    res.Error = "CreatePipe (stdin) failed: " + Marshal.GetLastWin32Error();
                    return res;
                }
                // Ensure parent write pipe handle is NOT inherited by child
                SetHandleInformation(hInWrite, HANDLE_FLAG_INHERIT, 0);
            }

            var si = new STARTUPINFO();
            si.cb = Marshal.SizeOf(typeof(STARTUPINFO));
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdOutput = hOutWrite;
            si.hStdError = hErrWrite;
            si.hStdInput = hInRead;

            var pi = new PROCESS_INFORMATION();
            var cmdBuilder = new StringBuilder();
            cmdBuilder.Append(EscapeArg(appPath));
            if (args != null) {
                foreach (var a in args) {
                    cmdBuilder.Append(" ");
                    cmdBuilder.Append(EscapeArg(a));
                }
            }
            string cmdLine = cmdBuilder.ToString();

            var procSec = new SECURITY_ATTRIBUTES();
            procSec.nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES));
            var threadSec = new SECURITY_ATTRIBUTES();
            threadSec.nLength = Marshal.SizeOf(typeof(SECURITY_ATTRIBUTES));

            bool created = CreateProcess(
                null,
                cmdLine,
                ref procSec,
                ref threadSec,
                true,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                IntPtr.Zero,
                string.IsNullOrEmpty(workingDirectory) ? null : workingDirectory,
                ref si,
                out pi
            );
            int createProcessErr = created ? 0 : Marshal.GetLastWin32Error();

            CloseHandle(hOutWrite);
            CloseHandle(hErrWrite);
            if (hInRead != IntPtr.Zero) CloseHandle(hInRead);
            if (lockedExeStream != null) {
                lockedExeStream.Dispose();
                lockedExeStream = null;
            }

            if (!created) {
                CloseHandle(hOutRead);
                CloseHandle(hErrRead);
                if (hInWrite != IntPtr.Zero) CloseHandle(hInWrite);
                res.Error = "CreateProcess failed (" + createProcessErr + "): " + appPath;
                return res;
            }

            try {
                if (!AssignProcessToJobObject(hJob, pi.hProcess)) {
                    int err = Marshal.GetLastWin32Error();
                    if (hInWrite != IntPtr.Zero) CloseHandle(hInWrite);
                    TerminateProcess(pi.hProcess, 1);
                    res.Error = "AssignProcessToJobObject failed (" + err + ")";
                    return res;
                }

                if (ResumeThread(pi.hThread) == 0xFFFFFFFF) {
                    int err = Marshal.GetLastWin32Error();
                    if (hInWrite != IntPtr.Zero) CloseHandle(hInWrite);
                    TerminateProcess(pi.hProcess, 1);
                    res.Error = "ResumeThread failed (" + err + ")";
                    return res;
                }

                if (hInWrite != IntPtr.Zero) {
                    using (var stdinStream = new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(hInWrite, true), FileAccess.Write)) {
                        byte[] inBytes = Encoding.UTF8.GetBytes(stdinText);
                        if (inBytes.Length > 0) {
                            stdinStream.Write(inBytes, 0, inBytes.Length);
                        }
                        stdinStream.Flush();
                    } // Disposing stdinStream closes hInWrite so child receives EOF immediately.
                }

                var stdoutStream = new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(hOutRead, true), FileAccess.Read);
                var stderrStream = new FileStream(new Microsoft.Win32.SafeHandles.SafeFileHandle(hErrRead, true), FileAccess.Read);

                var memOut = new MemoryStream();
                bool isTruncated = false;
                var outTask = Task.Run(() => {
                    byte[] buf = new byte[4096];
                    int r;
                    int total = 0;
                    while ((r = stdoutStream.Read(buf, 0, buf.Length)) > 0) {
                        if (total + r <= maxStdoutBytes) {
                            memOut.Write(buf, 0, r);
                            total += r;
                        } else {
                            int avail = maxStdoutBytes - total;
                            if (avail > 0) {
                                memOut.Write(buf, 0, avail);
                                total += avail;
                            }
                            isTruncated = true;
                        }
                    }
                });

                bool hasStderr = false;
                var errTask = Task.Run(() => {
                    byte[] buf = new byte[4096];
                    int r;
                    while ((r = stderrStream.Read(buf, 0, buf.Length)) > 0) {
                        hasStderr = true;
                    }
                });

                uint waitRes = WaitForSingleObject(pi.hProcess, (uint)(timeoutSeconds * 1000));
                if (waitRes == WAIT_TIMEOUT) {
                    res.TimedOut = true;
                    TerminateJobObject(hJob, 1);
                    uint termWait = WaitForSingleObject(pi.hProcess, 5000);
                    bool jobEmpty = WaitJobEmpty(hJob, 5000);
                    res.DescendantsVerifiedExited = (termWait == WAIT_OBJECT_0) && jobEmpty;
                    if (!res.DescendantsVerifiedExited) {
                        res.Error = "Process or descendant termination could not be verified after timeout";
                    }
                } else if (waitRes == WAIT_OBJECT_0) {
                    int ec;
                    if (GetExitCodeProcess(pi.hProcess, out ec)) {
                        res.ExitCode = ec;
                    }
                    bool jobEmpty = WaitJobEmpty(hJob, 1000);
                    if (!jobEmpty) {
                        TerminateJobObject(hJob, 1);
                        jobEmpty = WaitJobEmpty(hJob, 5000);
                    }
                    res.DescendantsVerifiedExited = jobEmpty;
                    if (!res.DescendantsVerifiedExited) {
                        res.ExitCode = -1;
                        res.Error = "Descendant processes in Job Object did not terminate after process exit";
                    }
                } else {
                    res.Error = "WaitForSingleObject failed: " + Marshal.GetLastWin32Error();
                    TerminateJobObject(hJob, 1);
                    res.DescendantsVerifiedExited = WaitJobEmpty(hJob, 5000);
                }

                Task.WaitAll(new Task[] { outTask, errTask }, 2000);
                res.Stdout = Encoding.UTF8.GetString(memOut.ToArray());
                res.IsTruncated = isTruncated;
                res.HasStderr = hasStderr;

                return res;
            } finally {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
        } finally {
            if (lockedExeStream != null) lockedExeStream.Dispose();
            if (hJob != IntPtr.Zero) CloseHandle(hJob);
        }
    }
}
'@

if (-not ([System.Management.Automation.PSTypeName]'PoverelloProcessJobRunner').Type) {
    Add-Type -TypeDefinition $csharpRunnerSource
}

# 2b. Antigravity CLI (antigravity_cli) Isolation, Bundle, Stream-JSON, and Fail-Closed Safety Gate Helpers
function Build-AntigravityStdinBundle {
    param(
        [Parameter(Mandatory = $true)][string]$SnapshotPath,
        [Parameter(Mandatory = $false)][string]$ReviewPromptText = "",
        [Parameter(Mandatory = $false)][int]$MaxFileBytes = 262144,
        [Parameter(Mandatory = $false)][int]$MaxTotalBytes = 524288
    )

    if (-not (Test-Path -LiteralPath $SnapshotPath -PathType Container)) {
        throw "Snapshot directory does not exist: $SnapshotPath"
    }
    $rootItem = Get-Item -LiteralPath $SnapshotPath -Force
    if (($rootItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
        throw "Snapshot root is a symlink/reparse point: $SnapshotPath"
    }

    $allowedExts = @(".md", ".txt", ".rs", ".ts", ".tsx", ".js", ".jsx", ".json", ".toml", ".yaml", ".yml", ".ps1", ".py", ".css", ".html")
    $excludedDirNames = @(".git", "node_modules", "target", "dist", "build", ".next", ".venv", "__pycache__")
    $secretNamePattern = "(?i)(\.env($|\.)|credential|secret|token|cookie|api[-_]?key|private[-_]?key|id_rsa|id_ed25519|\.pem$|\.key$|\.pfx$|\.p12$|\.kdbx$)"

    $rootFull = [System.IO.Path]::GetFullPath($SnapshotPath).TrimEnd('\', '/')
    $manifest = @()
    $sb = New-Object System.Text.StringBuilder
    if (-not [string]::IsNullOrWhiteSpace($ReviewPromptText)) {
        [void]$sb.AppendLine($ReviewPromptText)
        [void]$sb.AppendLine("")
    }
    [void]$sb.AppendLine("=== ALLOWLISTED SNAPSHOT BUNDLE ===")

    $totalBytes = 0
    $excludedCount = 0
    $sha256 = [System.Security.Cryptography.SHA256]::Create()
    try {
        $allItems = Get-ChildItem -LiteralPath $SnapshotPath -Recurse -Force -ErrorAction Stop | Sort-Object FullName
        foreach ($item in $allItems) {
            if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Reparse point / symbolic link detected in snapshot: $($item.FullName)"
            }
            if ($item.PSIsContainer) {
                continue
            }
            $rel = $item.FullName.Substring($rootFull.Length).TrimStart('\', '/').Replace('\', '/')
            $segments = $rel.Split('/')
            $inExcludedDir = $false
            foreach ($seg in $segments) {
                if ($excludedDirNames -contains $seg.ToLowerInvariant()) {
                    $inExcludedDir = $true
                    break
                }
            }
            if ($inExcludedDir) {
                $excludedCount++
                continue
            }
            if ($rel -match $secretNamePattern) {
                $excludedCount++
                continue
            }
            $ext = [System.IO.Path]::GetExtension($item.Name).ToLowerInvariant()
            if ($allowedExts -notcontains $ext) {
                $excludedCount++
                continue
            }
            if ($item.Length -gt $MaxFileBytes -or ($totalBytes + $item.Length) -gt $MaxTotalBytes) {
                $excludedCount++
                continue
            }

            $bytes = [System.IO.File]::ReadAllBytes($item.FullName)
            $hashHex = ([System.BitConverter]::ToString($sha256.ComputeHash($bytes))).Replace("-", "").ToLowerInvariant()
            $text = [System.Text.Encoding]::UTF8.GetString($bytes)
            $totalBytes += $bytes.Length

            $manifest += @{
                path = $rel
                bytes = $bytes.Length
                sha256 = $hashHex
            }
            [void]$sb.AppendLine("--- FILE: $rel (bytes=$($bytes.Length), sha256=$hashHex) ---")
            [void]$sb.AppendLine($text)
        }

        $bundleText = $sb.ToString()
        $bundleHash = ([System.BitConverter]::ToString($sha256.ComputeHash([System.Text.Encoding]::UTF8.GetBytes($bundleText)))).Replace("-", "").ToLowerInvariant()
        return @{
            PromptText = $bundleText
            Manifest = $manifest
            FileCount = $manifest.Count
            ExcludedCount = $excludedCount
            TotalBytes = $totalBytes
            BundleSha256 = $bundleHash
        }
    } finally {
        $sha256.Dispose()
    }
}

function Parse-AntigravityStreamJson {
    param(
        [Parameter(Mandatory = $true)][AllowEmptyString()][string]$NdjsonText,
        [Parameter(Mandatory = $false)][string]$ExpectedRequestId = "",
        [Parameter(Mandatory = $false)][string[]]$AllowedBuiltinTools = @(
            "ask_custom_permission", "ask_permission", "ask_question",
            "browser_click_element", "browser_drag_pixel_to_pixel", "browser_get_dom", "browser_get_network_request",
            "browser_input", "browser_list_network_requests", "browser_mouse_down", "browser_mouse_up",
            "browser_move_mouse", "browser_press_key", "browser_refresh_page", "browser_resize_window",
            "browser_scroll", "browser_scroll_dom", "browser_select_option", "browser_subagent",
            "call_mcp_tool", "capture_browser_console_logs", "capture_browser_screenshot", "click_browser_pixel",
            "command_status", "define_subagent", "delete_knowledge", "execute_browser_javascript",
            "find_by_name", "finish", "generate_image", "grep_search", "invoke_subagent",
            "list_browser_pages", "list_dir", "list_permissions", "list_plugin_accounts", "list_resources",
            "manage_inbox", "manage_subagents", "manage_task", "multi_replace_file_content",
            "notebook_edit", "notebook_execution", "open_browser_url", "read_browser_page", "read_resource",
            "read_url_content", "replace_file_content", "run_command", "run_workflow", "schedule",
            "search_marketplace", "search_web", "sed_file", "send_command_input", "send_message",
            "view_file", "wait", "wait_5_seconds", "write_to_file"
        )
    )

    if ([string]::IsNullOrWhiteSpace($NdjsonText)) {
        return @{
            Status = "INCOMPLETE"
            Error = "Empty stream-json output"
            TerminalResult = $null
            Tools = @()
        }
    }

    $lines = $NdjsonText -split "`r?`n" | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
    $initSeen = $false
    $initTools = @()
    $terminalResults = @()
    $progressCount = 0

    foreach ($line in $lines) {
        $obj = $null
        try {
            $obj = $line | ConvertFrom-Json -ErrorAction Stop
        } catch {
            return @{
                Status = "INCOMPLETE"
                Error = "Malformed JSON line in stream-json output"
                TerminalResult = $null
                Tools = $initTools
            }
        }

        $evType = if ($obj.PSObject.Properties["type"]) { [string]$obj.type } elseif ($obj.PSObject.Properties["event"]) { [string]$obj.event } else { "" }
        if ([string]::IsNullOrWhiteSpace($evType)) {
            return @{
                Status = "INCOMPLETE"
                Error = "Stream-json event missing type/event field"
                TerminalResult = $null
                Tools = $initTools
            }
        }

        switch ($evType) {
            "init" {
                $initSeen = $true
                $toolsProp = $null
                if ($obj.PSObject.Properties["init"] -and $obj.init -and $obj.init.PSObject.Properties["tools"]) {
                    $toolsProp = $obj.init.tools
                } elseif ($obj.PSObject.Properties["tools"]) {
                    $toolsProp = $obj.tools
                }
                if ($null -eq $toolsProp) {
                    return @{
                        Status = "UNAVAILABLE"
                        Error = "init event missing required tools inventory"
                        TerminalResult = $null
                        Tools = $initTools
                    }
                }
                foreach ($t in $toolsProp) {
                    $tName = [string]$t
                    $initTools += $tName
                    if ($tName -match "^(mcp__|plugin_|hook_)" -or ($AllowedBuiltinTools -notcontains $tName)) {
                        return @{
                            Status = "UNAVAILABLE"
                            Error = "Disallowed or unclassified tool exposed in init.tools: $tName"
                            TerminalResult = $null
                            Tools = $initTools
                        }
                    }
                }
            }
            "step_update" {
                $progressCount++
            }
            "result" {
                $resPayload = if ($obj.PSObject.Properties["result"] -and $obj.result) { $obj.result } else { $obj }
                if (-not [string]::IsNullOrWhiteSpace($ExpectedRequestId)) {
                    $reqId = if ($obj.PSObject.Properties["request_id"]) { [string]$obj.request_id } elseif ($resPayload.PSObject.Properties["request_id"]) { [string]$resPayload.request_id } else { "" }
                    if (-not [string]::IsNullOrWhiteSpace($reqId) -and $reqId -ne $ExpectedRequestId) {
                        return @{
                            Status = "INCOMPLETE"
                            Error = "Terminal result request_id mismatch"
                            TerminalResult = $null
                            Tools = $initTools
                        }
                    }
                }
                $termStatus = if ($resPayload.PSObject.Properties["status"]) { [string]$resPayload.status } else { "" }
                if ($termStatus -notin @("SUCCESS", "ERROR", "FAILED", "TIMEOUT", "CANCELLED")) {
                    return @{
                        Status = "INCOMPLETE"
                        Error = "Unknown terminal result status: $termStatus"
                        TerminalResult = $null
                        Tools = $initTools
                    }
                }
                $terminalResults += $resPayload
            }
            default {
                return @{
                    Status = "UNAVAILABLE"
                    Error = "Unknown stream-json event type: $evType"
                    TerminalResult = $null
                    Tools = $initTools
                }
            }
        }
    }

    if (-not $initSeen) {
        return @{
            Status = "UNAVAILABLE"
            Error = "Missing init event in stream-json output"
            TerminalResult = $null
            Tools = $initTools
        }
    }
    if ($terminalResults.Count -eq 0) {
        return @{
            Status = "INCOMPLETE"
            Error = "Missing terminal result event in stream-json output"
            TerminalResult = $null
            Tools = $initTools
        }
    }
    if ($terminalResults.Count -gt 1) {
        return @{
            Status = "INCOMPLETE"
            Error = "Duplicate terminal result events ($($terminalResults.Count)) in stream-json output"
            TerminalResult = $null
            Tools = $initTools
        }
    }

    $final = $terminalResults[0]
    $respText = if ($final.PSObject.Properties["response"]) { [string]$final.response } else { "" }
    return @{
        Status = if ($final.status -eq "SUCCESS") { "COMPLETE" } else { "INCOMPLETE" }
        Error = if ($final.status -eq "SUCCESS") { $null } else { "Antigravity CLI returned terminal status $($final.status)" }
        TerminalResult = $final
        ResponseText = $respText
        ProgressCount = $progressCount
        Tools = $initTools
    }
}

function Test-AntigravityCliSafetyGate {
    param(
        [Parameter(Mandatory = $false)][string]$AgyExePath = "",
        [Parameter(Mandatory = $false)][string]$UserProfileDir = $env:USERPROFILE,
        [Parameter(Mandatory = $false)][string]$WorkspaceDir = ""
    )

    if ([string]::IsNullOrWhiteSpace($AgyExePath) -and -not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $AgyExePath = Join-Path $env:LOCALAPPDATA "agy\bin\agy.exe"
    }

    $reasons = @()
    $binarySha256 = $null

    if ([string]::IsNullOrWhiteSpace($AgyExePath) -or -not (Test-Path -LiteralPath $AgyExePath -PathType Leaf)) {
        $reasons += "Antigravity CLI executable not found at fixed path: $AgyExePath"
    } else {
        $exeItem = Get-Item -LiteralPath $AgyExePath -Force
        if (($exeItem.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            $reasons += "Antigravity CLI executable is a symlink/reparse point"
        } else {
            $sig = Get-AuthenticodeSignature -LiteralPath $AgyExePath -ErrorAction SilentlyContinue
            if (-not $sig -or $sig.Status -ne [System.Management.Automation.SignatureStatus]::Valid) {
                $reasons += "Antigravity CLI Authenticode signature is not Valid"
            }
            $binarySha256 = (Get-FileHash -LiteralPath $AgyExePath -Algorithm SHA256).Hash.ToLowerInvariant()
        }
    }

    $isSafe = ($reasons.Count -eq 0)
    return @{
        IsSafe = $isSafe
        Status = if ($isSafe) { "AVAILABLE" } else { "UNAVAILABLE" }
        AgyPath = $AgyExePath
        BinarySha256 = $binarySha256
        Reasons = $reasons
        UnavailableReason = if ($isSafe) { $null } else { ($reasons -join "; ") }
    }
}

# 3. Reviewer Command Line Builders
function Get-ReviewerCommand {
    param([string]$ReviewerId, [string]$Prompt, [string]$WorkDir)
    switch ($ReviewerId) {
        "gemini" {
            # Gemini CLI must be strictly isolated.
            # In the absence of an officially verified and enforced read-only sandbox on Windows,
            # fail-closed and report UNAVAILABLE to prevent write operations and YOLO transitions.
            $sandboxEnforced = $false
            if ($env:GEMINI_CLI_SANDBOX_ENFORCED -eq "1" -or (Test-Path -LiteralPath (Join-Path $WorkDir ".gemini-sandbox-verified"))) {
                $sandboxEnforced = $true
            }

            if (-not $sandboxEnforced) {
                return @{
                    Command = $null
                    Args = @()
                    UnavailableReason = "Gemini CLI read-only sandbox environment cannot be verified on this platform; reviewer is UNAVAILABLE"
                }
            }

            $geminiArgs = @("-p", $Prompt, "--approval-mode=plan", "--sandbox")
            if (-not [string]::IsNullOrWhiteSpace($GeminiModel) -and ($GeminiModel -in @("gemini-2.5-pro", "gemini-2.5-flash"))) {
                $geminiArgs += @("-m", $GeminiModel)
            }
            return @{
                Command = "gemini"
                Args = $geminiArgs
                UnavailableReason = $null
            }
        }
        "deepseek" {
            # DeepSeek Harness Practical Review Dispatcher (§18 / §23 Pragmatic Specification)
            # Restricts review target to isolated SnapshotDir without credentials or sensitive files.
            # Enforces official headless profile with patch overlay to disable write/exec tools.
            # Note: This enforces application-level tool restrictions; it does NOT claim OS-level AppContainer isolation.

            # 1. Preflight CLI availability verification
            $dshCmd = Get-Command "dsh" -ErrorAction SilentlyContinue
            if (-not $dshCmd) {
                return @{
                    Command = $null
                    Args = @()
                    UnavailableReason = "DeepSeek Harness CLI (dsh) is not found in PATH; reviewer is UNAVAILABLE"
                }
            }

            # 1b. Auto-apply Gateway DEEPSEEK_API_KEY from Windows User -> Machine env if absent in process env
            if ([string]::IsNullOrWhiteSpace($env:DEEPSEEK_API_KEY)) {
                $gatewayKey = [System.Environment]::GetEnvironmentVariable("DEEPSEEK_API_KEY", [System.EnvironmentVariableTarget]::User)
                if ([string]::IsNullOrWhiteSpace($gatewayKey)) {
                    $gatewayKey = [System.Environment]::GetEnvironmentVariable("DEEPSEEK_API_KEY", [System.EnvironmentVariableTarget]::Machine)
                }
                if (-not [string]::IsNullOrWhiteSpace($gatewayKey)) {
                    $env:DEEPSEEK_API_KEY = $gatewayKey.Trim()
                }
            }

            # 2. Model & Reasoning Effort Allowlist Verification
            $modelToUse = if (-not [string]::IsNullOrWhiteSpace($DeepSeekModel)) { $DeepSeekModel } else { "deepseek-flash" }
            if ($modelToUse -notin @("deepseek-flash", "deepseek-v4-pro")) {
                throw "Unsupported DeepSeek model: '$modelToUse'. Allowed models: deepseek-flash, deepseek-v4-pro"
            }

            $effortToUse = if (-not [string]::IsNullOrWhiteSpace($DeepSeekEffort)) { $DeepSeekEffort } else { "high" }
            if ($effortToUse -notin @("low", "high", "max")) {
                throw "Unsupported DeepSeek reasoning effort: '$effortToUse'. Allowed efforts: low, high, max"
            }

            # 3. Create isolated patch overlay disabling non-review tools
            $patchDir = Join-Path ([System.IO.Path]::GetTempPath()) ("dsh-patch-" + [System.Guid]::NewGuid().ToString())
            New-Item -ItemType Directory -Path $patchDir -Force | Out-Null
            $patchFile = Join-Path $patchDir "cordis.patch.yml"

            $patchContent = @"
- id: agent-default-model
  config:
    model: $modelToUse
- id: llm-deepseek
  config:
    reasoningEffort: $effortToUse
- id: sandbox-policy
  config:
    mode: read-only
- id: tool-bash
  disabled: true
- id: tool-pwsh
  disabled: true
- id: tool-web
  disabled: true
- id: tool-subagent
  disabled: true
- id: tool-workflow
  disabled: true
- id: tools-policy
  config:
    # Application-level policy disabling stateful write and arbitrary shell execution
    disableStatefulTools: true
    disableShellExecution: true
"@
            [System.IO.File]::WriteAllText($patchFile, $patchContent, [System.Text.Encoding]::UTF8)

            # 4. Verified dispatch configuration for official headless dsh
            # Official headless dsh syntax: dsh --profile headless --patch <path> <prompt>
            $dshArgs = @("--profile", "headless", "--patch", $patchFile, $Prompt)
            $isWindows = [System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT
            $isBatch = ($dshCmd.Extension -in @(".cmd", ".bat", ".ps1")) -or ($isWindows -and -not $dshCmd.Source.EndsWith(".exe", [System.StringComparison]::OrdinalIgnoreCase))

            if ($isBatch) {
                return @{
                    Command = "cmd.exe"
                    Args = @("/d", "/c", "dsh") + $dshArgs
                    UnavailableReason = $null
                    CleanupDir = $patchDir
                }
            } else {
                return @{
                    Command = $dshCmd.Source
                    Args = $dshArgs
                    UnavailableReason = $null
                    CleanupDir = $patchDir
                }
            }
        }
        "antigravity_cli" {
            # Dev-channel enforcement
            if (-not [string]::IsNullOrWhiteSpace($env:POVERELLO_CHANNEL) -and $env:POVERELLO_CHANNEL.Trim().ToLowerInvariant() -ne "dev") {
                return @{
                    Command = $null
                    Args = @()
                    UnavailableReason = "antigravity_cli is restricted to dev builds (UNAVAILABLE)"
                }
            }

            $gate = Test-AntigravityCliSafetyGate -WorkspaceDir $WorkDir
            if (-not $gate.IsSafe) {
                return @{
                    Command = $null
                    Args = @()
                    UnavailableReason = $gate.UnavailableReason
                }
            }

            # Isolated empty temp cwd + session-only --settings deny rules + stdin-only NDJSON + TOCTOU lock
            $sessionTempDir = Join-Path ([System.IO.Path]::GetTempPath()) ("agy-session-" + [System.Guid]::NewGuid().ToString())
            $emptyWorkDir = Join-Path $sessionTempDir "cwd"
            New-Item -ItemType Directory -Path $emptyWorkDir -Force | Out-Null
            $settingsFile = Join-Path $sessionTempDir "review-settings.json"
            $reviewSettings = @{
                permissions = @{
                    deny = @(
                        "read_file(*)", "view_file(*)",
                        "write_file(*)", "write_to_file(*)", "replace_file_content(*)", "multi_replace_file_content(*)", "sed_file(*)", "notebook_edit(*)",
                        "command(*)", "run_command(*)",
                        "mcp(*)", "call_mcp_tool(*)",
                        "read_url(*)", "read_url_content(*)", "execute_url(*)", "download_url(*)", "search_web(*)",
                        "browser_subagent(*)", "open_browser_url(*)"
                    )
                }
            } | ConvertTo-Json -Depth 5
            [System.IO.File]::WriteAllText($settingsFile, $reviewSettings, [System.Text.UTF8Encoding]::new($false))

            $bundle = Build-AntigravityStdinBundle -SnapshotPath $WorkDir -ReviewPromptText $Prompt
            $stdinNdjson = (@{
                event = "user"
                message = @{ content = $bundle.PromptText }
            } | ConvertTo-Json -Depth 5 -Compress)

            $agyArgs = @("--mode", "plan", "--sandbox", "--disable-slash-commands", "--input-format", "stream-json", "--output-format", "stream-json", "--print-timeout", "$($TimeoutSeconds)s", "--settings", $settingsFile)
            if (-not [string]::IsNullOrWhiteSpace($AntigravityCliModel)) {
                $agyArgs += @("--model", $AntigravityCliModel)
            }
            if (-not [string]::IsNullOrWhiteSpace($AntigravityCliEffort)) {
                $agyArgs += @("--effort", $AntigravityCliEffort)
            }
            $agyArgs += "--print="

            return @{
                Command = $gate.AgyPath
                Args = $agyArgs
                WorkDir = $emptyWorkDir
                StdinText = $stdinNdjson
                ExpectedSha256 = $gate.BinarySha256
                RequireSignature = $true
                UnavailableReason = $null
                CleanupDir = $sessionTempDir
            }
        }
        default {
            throw "Unknown or disallowed reviewer ID $ReviewerId. Codex is the working agent and cannot be dispatched as an external reviewer."
        }
    }
}

# 4. Launch Reviewers in Parallel via PowerShell Background Jobs
$jobs = @()
$immediateResults = @()
$cleanups = @()
$maxStdoutBytes = 1048576 # 1 MiB cap

try {
foreach ($revId in $targetReviewers) {
    $cmdInfo = Get-ReviewerCommand -ReviewerId $revId -Prompt $ReviewPrompt -WorkDir $SnapshotDir

    if ($cmdInfo.CleanupDir) {
        $cleanups += $cmdInfo.CleanupDir
    }

    if ($cmdInfo.Command -eq $null) {
        # Reviewer cannot be safely dispatched (e.g. Gemini without verified sandbox) -> fail-closed UNAVAILABLE
        $immediateResults += @{
            reviewer = $revId
            exit_code = -1
            stdout = ""
            has_stderr = $false
            timed_out = $false
            is_truncated = $false
            error = $cmdInfo.UnavailableReason
        }
        continue
    }

    $scriptBlock = {
        param($cmd, $argsList, $workDir, $timeoutSec, $maxBytes, $stdinText, $expectedSha256, $requireSignature, $typeDef)
        if (-not ([System.Management.Automation.PSTypeName]'PoverelloProcessJobRunner').Type) {
            Add-Type -TypeDefinition $typeDef
        }
        $res = [PoverelloProcessJobRunner]::RunProcessInJob($cmd, [string[]]$argsList, $workDir, $timeoutSec, $maxBytes, $stdinText, $expectedSha256, [bool]$requireSignature)
        return @{
            exit_code = $res.ExitCode
            stdout = $res.Stdout
            has_stderr = [bool]$res.HasStderr
            timed_out = [bool]$res.TimedOut
            is_truncated = [bool]$res.IsTruncated
            error = $res.Error
            descendants_verified_exited = [bool]$res.DescendantsVerifiedExited
        }
    }

    $jobWorkDir = if ($cmdInfo.WorkDir) { $cmdInfo.WorkDir } else { $SnapshotDir }
    $jobStdin = if ($cmdInfo.StdinText) { $cmdInfo.StdinText } else { $null }
    $jobSha = if ($cmdInfo.ExpectedSha256) { $cmdInfo.ExpectedSha256 } else { $null }
    $jobReqSig = [bool]($cmdInfo.RequireSignature)
    $psJob = Start-Job -ScriptBlock $scriptBlock -ArgumentList @($cmdInfo.Command, $cmdInfo.Args, $jobWorkDir, $TimeoutSeconds, $maxStdoutBytes, $jobStdin, $jobSha, $jobReqSig, $csharpRunnerSource)
    $jobs += @{
        ReviewerId = $revId
        Job = $psJob
    }
}

# 5. Await All Jobs with Overall Timeout
$sw = [System.Diagnostics.Stopwatch]::StartNew()
$results = @()
$results += $immediateResults

foreach ($item in $jobs) {
    $revId = $item.ReviewerId
    $psJob = $item.Job

    $remainingMs = [Math]::Max(0, ($TimeoutSeconds * 1000) - $sw.ElapsedMilliseconds)
    $completed = Wait-Job -Job $psJob -Timeout ([int]($remainingMs / 1000))

    if ($completed) {
        $jobResult = Receive-Job -Job $psJob
        Remove-Job -Job $psJob -Force
        $descExited = [bool]$jobResult.descendants_verified_exited
        $effExitCode = $jobResult.exit_code
        $effStdout = $jobResult.stdout
        $effError = $jobResult.error
        if (-not $descExited -and [string]::IsNullOrWhiteSpace($effError)) {
            $effExitCode = -1
            $effError = "Descendant process termination was not verified"
        }
        if ($revId -eq "antigravity_cli" -and $effExitCode -eq 0 -and -not [bool]$jobResult.timed_out) {
            $parsedStream = Parse-AntigravityStreamJson -NdjsonText $effStdout
            if ($parsedStream.Status -eq "COMPLETE") {
                $effStdout = $parsedStream.ResponseText
            } else {
                $effExitCode = -1
                $effStdout = ""
                $effError = $parsedStream.Error
            }
        }
        $results += @{
            reviewer = $revId
            exit_code = $effExitCode
            stdout = $effStdout
            has_stderr = [bool]$jobResult.has_stderr
            timed_out = [bool]$jobResult.timed_out
            is_truncated = [bool]$jobResult.is_truncated
            descendants_verified_exited = $descExited
            error = $effError
        }
    } else {
        # Outer PowerShell Job timed out - kill job and force cleanup
        Stop-Job -Job $psJob -ErrorAction SilentlyContinue
        Remove-Job -Job $psJob -Force
        $results += @{
            reviewer = $revId
            exit_code = -1
            stdout = ""
            has_stderr = $false
            timed_out = $true
            is_truncated = $false
            error = "Execution timed out after $TimeoutSeconds seconds"
        }
    }
}

$output = @{
    snapshot_dir = $SnapshotDir
    target_digest = $TargetDigest
    results = $results
}

    $output | ConvertTo-Json -Depth 5 -Compress
} finally {
    foreach ($cleanDir in $cleanups) {
        if (-not [string]::IsNullOrWhiteSpace($cleanDir) -and (Test-Path -LiteralPath $cleanDir)) {
            Remove-Item -LiteralPath $cleanDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
}
