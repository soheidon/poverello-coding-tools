# Windows Development Troubleshooting

This page records Windows-specific development findings for Poverello. It separates observations from hypotheses; the findings below are not proof of a root cause unless stated.

## Running stable and development builds together

The development Tauri configuration must use an identifier different from the stable application. `ANTHRO_BRIDGE_CHANNEL=dev` separates Poverello's own development configuration, but does not by itself change Tauri's identifier or WebView2 profile.

The repository's current configuration uses:

- Stable identifier: `com.soheidon.anthro-bridge`
- Development identifier: `com.soheidon.anthro-bridge.development`
- Development window name: `Poverello Dev`
- Development command: `npm run tauri:dev`, which explicitly loads `src-tauri/tauri.dev.conf.json`

Tauri resolves the default Windows WebView2 data root from the local data directory and the Tauri identifier. The stable WebView2 process observed during this investigation used:

```text
%LOCALAPPDATA%\com.soheidon.anthro-bridge\EBWebView
```

The development application should therefore have a distinct path rooted at its development identifier. The startup diagnostic uses the merged runtime Tauri configuration and includes `EBWebView` when matching process command lines.

### Earlier WebView2 investigations

- Installed Poverello 0.28.3 was observed running with the stable profile above.
- Earlier 0.28.4 launches using the repository-local `target-tauri-dev` output reported WebView2 HRESULT `0x800700AA`.
- The diagnostic reported the distinct development profile and found no `msedgewebview2.exe` command line containing that path. This did not establish why WebView2 returned the error.
- Earlier isolated comparisons using temporary identifiers were reported to start successfully, but their complete commands and artifacts are not stored here. Treat that as historical comparison evidence, not as a successful verification of the current `tauri:dev` configuration.
- A retained temporary config using `com.soheidon.anthro-bridge.commitprobe.current` and its populated WebView2 profile were found. Replaying that identifier through the current `tauri:dev` script with the known build environment still failed with `0x800700AA`; the previous success is therefore not reproducible from the retained artifacts alone.

### Confirmed build-output integrity-level issue (2026-12-01)

A controlled comparison isolated the build output location as a cause of the current development startup failure:

- The current `target-tauri-dev/debug/anthro-bridge.exe` had a `Low Mandatory Level` label. An executable from the ordinary-ACL comparison directory had no low-integrity label.
- Creating each executable suspended from the same medium-integrity parent produced a Low token (`S-1-16-4096`) for the repository-local executable and a Medium token (`S-1-16-8192`) for the ordinary-ACL executable.
- The current executable and a copy placed in the ordinary-ACL directory had identical SHA-256 values. Their companion `anthro_bridge_lib.dll` files also matched. From the repository GUI working directory, the Low-labeled placement failed during Tauri's initial window setup with `Access is denied`; the byte-identical copy started and created its WebView2 process.
- Current source, runtime configuration, package files, Cargo manifests/lockfile, frontend source, Rust source, MCP source, and Tauri resources were hash-checked against the successful comparison worktree. The current source was then built directly from the canonical repository using the ordinary-ACL external target directory below.

Verified process-scoped launch:

```powershell
Set-Location 'C:\Users\Sohei\dev\poverello-coding-tools\gui'
$env:CARGO_TARGET_DIR = 'C:\Users\Sohei\dev\poverello-cmp-target-20261201\cargo-rust-all'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
npm run tauri:dev -- --config 'C:\Users\Sohei\dev\poverello-cmp-target-20261201\neutral-target-tauri.json'
```

This launch succeeded while installed Poverello 0.28.3 remained running. The 0.28.4 process and its WebView2 process both had Medium Integrity. The observed WebView2 profile was `C:\Users\Sohei\AppData\Local\com.soheidon.anthro-bridge.neutraltarget.20261201\EBWebView`.

The variable `LOCALAPPDATA` alone did not redirect Tauri's WebView2 profile in this test; the actual process used the Windows local-data directory and the configured Tauri identifier. Use a distinct development identifier or Tauri `dataDirectory` when a separate profile is required, and verify the actual `--user-data-dir` command line.

**Conclusion:** the Low-integrity executable placement is a demonstrated cause of the controlled `Access is denied` startup failure. Building to a normal-ACL external `CARGO_TARGET_DIR` allowed the current source to start alongside 0.28.3. The original `0x800700AA` was not reproduced in this controlled A/B test, so its exact relationship to the Low-integrity condition remains unconfirmed.

### Safe development procedure

For ordinary development, do not set `CARGO_TARGET_DIR`; let Cargo use the repository's default `target` directory. A stale process-scoped override can select a build directory with different permissions and can make the `ring` MSVC build fail. Before running the normal command, inspect the current PowerShell process environment:

```powershell
Set-Location 'C:\Users\Sohei\dev\poverello-coding-tools\gui'
Get-ChildItem Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
```

If a comparison or other temporary task set the variable, remove it from that PowerShell process before ordinary development:

```powershell
Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
npm run tauri:dev
```

The successful external-target launch recorded above was a controlled comparison using a temporary target directory and Tauri config override; it is historical experiment evidence, not the ordinary development procedure. In ordinary development, `npm run tauri:dev` loads `src-tauri/tauri.dev.conf.json` and uses `com.soheidon.anthro-bridge.development`. Keep the development identifier distinct from the stable identifier. `CARGO_PROFILE_DEV_DEBUG=0` was previously reported as a temporary workaround for D8050; the later successful ordinary launch was reported after unsetting `CARGO_TARGET_DIR`, but the available report does not establish whether `CARGO_PROFILE_DEV_DEBUG` was also unset. Do not persist either override in repository or user/system environment settings based on this finding.

To inspect WebView2 processes and their profile paths without stopping them:

```powershell
Get-CimInstance Win32_Process |
  Where-Object { $_.Name -eq 'msedgewebview2.exe' -and $_.CommandLine -match '--user-data-dir' } |
  Select-Object ProcessId, ParentProcessId, CommandLine
```

Close an application through its normal UI when finished. Do not terminate the installed stable application to make a development launch succeed. Do not delete or move either WebView2 profile as a diagnostic shortcut.

## MSVC D8050 while building `ring`

During the 0.28.4 development investigation, Cargo/`cc-rs` failed to compile C code in `ring v0.17.14` with MSVC D8050. A direct invocation of `cl.exe` using the captured compiler arguments was reported to succeed, while the Cargo build failed. Comparisons involving PATH, `TEMP`/`TMP`, Visual Studio initialization, and Low Integrity by themselves did not identify a cause.

Setting `CARGO_PROFILE_DEV_DEBUG=0` for the development process was reported to allow the build to complete. This suppresses development debug information and is only a temporary workaround; it is not a root-cause fix and is not configured permanently in the repository.

**Root cause: unknown.** The difference between Cargo/`cc-rs` process execution and direct `cl.exe` execution was not fully isolated.

### Confirmed `CARGO_TARGET_DIR` trigger (2026-12-01)

The following process-environment condition was observed during the failing manual PowerShell run:

- `CARGO_TARGET_DIR` was set to `C:\Users\Sohei\dev\poverello-coding-tools\target-tauri-dev`.
- The user and system environment variables did not contain that setting; it was present only in the PowerShell process environment.
- With the override present, compiling `ring v0.17.14` with MSVC failed.
- After `Remove-Item Env:CARGO_TARGET_DIR`, the ordinary `npm run tauri:dev` command started successfully. A newly opened PowerShell also had `CARGO_TARGET_DIR` unset.

This establishes the stale process-scoped `CARGO_TARGET_DIR` override as the operational trigger for the observed failure and identifies unsetting it in that shell as the successful recovery. It does **not** establish why compiling `ring` specifically fails when that target directory is selected, nor prove that the directory's Low Integrity label caused the compiler failure. Keep that lower-level mechanism unconfirmed unless a controlled comparison directly demonstrates it.

**Development rule:** ordinary `npm run tauri:dev` runs should leave `CARGO_TARGET_DIR` unset. If a comparison experiment sets it, unset it in that PowerShell session when the experiment ends. This is a process-local practice; do not add a permanent ban or change user/system environment variables.

## ACL and integrity-label observations

A read-only `icacls` inspection on 2026-12-01 observed the following entries on the canonical repository root and `target-tauri-dev`:

```text
Everyone:(CI)(DENY)(DC)
Mandatory Label\Low Mandatory Level:(OI)(CI)(NW)
```

The `gui` directory showed inherited entries. This confirms that these ACL entries were present at inspection time; it does not identify who added them or when. DeepSeek Harness was considered as a possible source, but that attribution is unverified. The investigation did not establish that these ACLs caused D8050 or the WebView2 startup failure.

Do not change or reset ACLs based solely on their presence. Do not use `icacls /reset`, `/setintegritylevel`, `/grant`, or `/remove` on existing repository or build directories without a separate, evidence-based remediation plan.

## Evidence boundaries

- **Observed in this investigation:** stable and development identifiers differ in the checked working configuration; the stable WebView2 process used the stable identifier path; a Low-labeled executable received a Low token and failed Tauri window setup; the byte-identical executable in a normal-ACL target received a Medium token and started; current source built to the normal-ACL external target started alongside 0.28.3; the listed ACL entries were present when inspected.
- **Observed in the later manual PowerShell run:** process-scoped `CARGO_TARGET_DIR` pointed to `target-tauri-dev` while `ring v0.17.14` failed; after removing that variable, the ordinary `npm run tauri:dev` started successfully; user/system environment variables had no such setting and a new PowerShell had it unset.
- **Reported from earlier comparisons:** temporary unique identifiers allowed 0.28.2 and 0.28.4 to start alongside 0.28.3. Detailed artifacts are unavailable in this record.
- **Unresolved:** why `ring` compilation failed with the process-scoped `target-tauri-dev` override and succeeded after it was removed; whether Low Integrity or another property of that selected target contributed; whether the earlier `0x800700AA` has the same direct mechanism as the controlled Low-integrity `Access is denied` failure; the origin of the ACL entries; and whether those ACL entries contribute to D8050.
