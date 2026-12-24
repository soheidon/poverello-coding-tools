import { useState, useEffect, useCallback, type MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useTranslation } from "../i18n";
import { version } from "../../package.json";

export function isMacOS(): boolean {
  if (typeof navigator === "undefined") return false;
  return /mac/i.test(navigator.platform || "") || /macintosh|mac os x/i.test(navigator.userAgent || "");
}

interface TitleBarProps {
  activeTab?: "gateway" | "mcp" | "poverello" | "antigravityAutocode" | "codexAutocode" | "orchestrator" | "autoConverge" | "settings";
  onTabChange?: (tab: "gateway" | "mcp" | "poverello" | "antigravityAutocode" | "codexAutocode" | "orchestrator" | "autoConverge" | "settings") => void;
}

export default function TitleBar({
  activeTab = "gateway",
  onTabChange,
}: TitleBarProps) {
  const { t } = useTranslation();
  const macOS = isMacOS();
  const [title, setTitle] = useState<string>("Poverello");
  const [isMaximized, setIsMaximized] = useState<boolean>(false);

  useEffect(() => {
    let unlistenResize: (() => void) | undefined;
    let isMounted = true;

    async function initTitleAndState() {
      try {
        const appWindow = getCurrentWindow();
        const currentTitle = await appWindow.title();
        if (isMounted && currentTitle) {
          setTitle(currentTitle);
        }

        const max = await appWindow.isMaximized();
        if (isMounted) {
          setIsMaximized(max);
        }

        const unlisten = await appWindow.onResized(async () => {
          try {
            const currentMax = await appWindow.isMaximized();
            if (isMounted) {
              setIsMaximized(currentMax);
            }
          } catch (e) {
            console.error("Failed to check isMaximized on resize:", e);
          }
        });

        if (isMounted) {
          unlistenResize = unlisten;
        } else {
          unlisten();
        }
      } catch (e) {
        console.error("Failed to initialize TitleBar window state:", e);
      }
    }

    void initTitleAndState();

    return () => {
      isMounted = false;
      if (unlistenResize) {
        unlistenResize();
      }
    };
  }, []);

  const handleMinimize = useCallback(async () => {
    try {
      const appWindow = getCurrentWindow();
      await appWindow.minimize();
    } catch (e) {
      console.error("Failed to minimize window:", e);
    }
  }, []);

  const handleToggleMaximize = useCallback(async () => {
    try {
      const appWindow = getCurrentWindow();
      await appWindow.toggleMaximize();
      const max = await appWindow.isMaximized();
      setIsMaximized(max);
    } catch (e) {
      console.error("Failed to toggle maximize window:", e);
    }
  }, []);

  const handleClose = useCallback(async () => {
    try {
      const appWindow = getCurrentWindow();
      await appWindow.close();
    } catch (e) {
      console.error("Failed to close window:", e);
    }
  }, []);

  const handleDoubleClick = useCallback(() => {
    void handleToggleMaximize();
  }, [handleToggleMaximize]);

  const handleBrandMouseDown = useCallback((event: MouseEvent<HTMLDivElement>) => {
    if (event.button !== 0) {
      return;
    }

    void getCurrentWindow().startDragging().catch((error: unknown) => {
      console.error("Failed to start dragging window from app branding:", error);
    });
  }, []);

  return (
    <div className="custom-titlebar">
      {/* 1. App Branding & Workspace Index Tabs */}
      <div className="titlebar-left" style={macOS ? { paddingLeft: 90 } : undefined}>
        {!macOS && (
          <div
            className="titlebar-brand"
            data-tauri-drag-region
            onMouseDown={handleBrandMouseDown}
          >
            <img
              src="/app-icon.png"
              alt="App Icon"
              className="titlebar-icon"
            />
            <span className="titlebar-title" data-tauri-drag-region>
              {title}
            </span>
          </div>
        )}

        {onTabChange && (
          <div className="titlebar-tabs">
            {!macOS && (
              <button
                type="button"
                className={`titlebar-tab titlebar-tab-gateway ${activeTab === "gateway" ? "titlebar-tab-active" : ""}`}
                onClick={() => onTabChange("gateway")}
              >
                Gateway for Claude Desktop
              </button>
            )}

            {!macOS && (
              <button
                type="button"
                className={`titlebar-tab titlebar-tab-mcp ${activeTab === "mcp" ? "titlebar-tab-active" : ""}`}
                onClick={() => onTabChange("mcp")}
              >
                MCP for Antigravity
              </button>
            )}

            <button
              type="button"
              className={`titlebar-tab titlebar-tab-autocode titlebar-tab-poverello ${activeTab === "antigravityAutocode" || activeTab === "poverello" ? "titlebar-tab-active" : ""}`}
              onClick={() => onTabChange("antigravityAutocode")}
            >
              Antigravity Autocode
            </button>

            <button
              type="button"
              className={`titlebar-tab titlebar-tab-codex-autocode ${activeTab === "codexAutocode" ? "titlebar-tab-active" : ""}`}
              onClick={() => onTabChange("codexAutocode")}
            >
              {t("header.codexAutocode") || "Codex Autocode"}
            </button>

            <button
              type="button"
              className={`titlebar-tab titlebar-tab-settings ${activeTab === "settings" ? "titlebar-tab-active" : ""}`}
              onClick={() => onTabChange("settings")}
            >
              {t("header.settings")}
            </button>

            {!macOS && <span className="version-info titlebar-version">v{version}</span>}
          </div>
        )}
      </div>

      {/* 2. Central Spacer (Drag Region) */}
      <div
        className="titlebar-drag-spacer"
        data-tauri-drag-region
        onDoubleClick={handleDoubleClick}
      />

      {/* 4. Window Controls Region (Strictly NO drag-region; right-aligned brand+version on macOS) */}
      {macOS ? (
        <div
          className="titlebar-brand"
          data-tauri-drag-region
          onMouseDown={handleBrandMouseDown}
          style={{ paddingRight: 16, gap: 8, flexShrink: 0, display: "flex", alignItems: "center" }}
        >
          <img
            src="/app-icon.png"
            alt="App Icon"
            className="titlebar-icon"
          />
          <span className="titlebar-title" data-tauri-drag-region>
            {title}
          </span>
          <span
            className="version-info titlebar-version"
            data-tauri-drag-region
            style={{ marginBottom: 6, lineHeight: 1, padding: "0 2px" }}
          >
            v{version}
          </span>
        </div>
      ) : (
      <div className="titlebar-controls">
        <button
          type="button"
          className="titlebar-btn titlebar-btn-minimize"
          title="最小化"
          aria-label="最小化"
          onClick={handleMinimize}
        >
          <svg width="10" height="1" viewBox="0 0 10 1">
            <line x1="0" y1="0.5" x2="10" y2="0.5" stroke="currentColor" strokeWidth="1" />
          </svg>
        </button>

        <button
          type="button"
          className="titlebar-btn titlebar-btn-maximize"
          title={isMaximized ? "元に戻す" : "最大化"}
          aria-label={isMaximized ? "元に戻す" : "最大化"}
          onClick={handleToggleMaximize}
        >
          {isMaximized ? (
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
              <path
                d="M2.5 2.5V0.5H9.5V7.5H7.5M0.5 2.5H7.5V9.5H0.5V2.5Z"
                stroke="currentColor"
                strokeWidth="1"
              />
            </svg>
          ) : (
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none">
              <rect x="0.5" y="0.5" width="9" height="9" stroke="currentColor" strokeWidth="1" />
            </svg>
          )}
        </button>

        <button
          type="button"
          className="titlebar-btn titlebar-btn-close"
          title="閉じる"
          aria-label="閉じる"
          onClick={handleClose}
        >
          <svg width="10" height="10" viewBox="0 0 10 10">
            <line x1="0" y1="0" x2="10" y2="10" stroke="currentColor" strokeWidth="1.1" />
            <line x1="10" y1="0" x2="0" y2="10" stroke="currentColor" strokeWidth="1.1" />
          </svg>
        </button>
      </div>
      )}
    </div>
  );
}
