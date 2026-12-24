import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  ChevronDown,
  ChevronRight,
  PackagePlus,
  Plug,
  Plus,
  RefreshCw,
  Trash2,
} from "lucide-react";
import {
  parseArgsString,
  parseKeyValueLines,
  type McpScope,
  type McpServerInfo,
  type McpTransport,
  type UpsertMcpServerInput,
} from "../../lib/mcp";

type McpSectionProps = {
  workspacePath: string | null;
};

export default function McpSection({ workspacePath }: McpSectionProps) {
  const [servers, setServers] = useState<McpServerInfo[]>([]);
  const [loading, setLoading] = useState(true);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [serversExpanded, setServersExpanded] = useState(false);
  const [showAdd, setShowAdd] = useState(false);
  const [scope, setScope] = useState<McpScope>("global");
  const [transport, setTransport] = useState<McpTransport>("stdio");
  const [name, setName] = useState("");
  const [command, setCommand] = useState("");
  const [argsText, setArgsText] = useState("");
  const [envText, setEnvText] = useState("");
  const [url, setUrl] = useState("");
  const [headersText, setHeadersText] = useState("");

  const effectiveScope: McpScope =
    scope === "workspace" && !workspacePath ? "global" : scope;

  const loadServers = useCallback(async () => {
    setLoading(true);
    try {
      const list = await invoke<McpServerInfo[]>("list_mcp_servers", {
        workspace: workspacePath,
      });
      setServers(list);
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, [workspacePath]);

  useEffect(() => {
    void loadServers();
  }, [loadServers]);

  async function handleToggle(server: McpServerInfo) {
    setError(null);
    setNotice(null);
    const nextEnabled = !server.enabled;
    setServers((prev) =>
      prev.map((s) =>
        s.key === server.key
          ? {
              ...s,
              enabled: nextEnabled,
              status: nextEnabled ? s.status : "disconnected",
            }
          : s
      )
    );
    try {
      await invoke("toggle_mcp_server", {
        serverKey: server.key,
        enabled: nextEnabled,
      });
    } catch (e) {
      setError(String(e));
      void loadServers();
    }
  }

  async function handleTest(server: McpServerInfo) {
    setBusyKey(server.key);
    setError(null);
    setNotice(null);
    try {
      const updated = await invoke<McpServerInfo>("test_mcp_server", {
        workspace: workspacePath,
        serverKey: server.key,
      });
      setServers((prev) =>
        prev.map((s) => (s.key === updated.key ? updated : s))
      );
      if (updated.status === "connected") {
        setNotice(
          `Connected to "${updated.name}" (${updated.tools.length} tool${
            updated.tools.length === 1 ? "" : "s"
          }).`
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleAdd() {
    setBusyKey("add");
    setError(null);
    setNotice(null);
    try {
      const input: UpsertMcpServerInput = {
        name: name.trim(),
        scope: effectiveScope,
        transport,
        command: transport === "stdio" ? command.trim() : null,
        args: transport === "stdio" ? parseArgsString(argsText) : [],
        env: transport === "stdio" ? parseKeyValueLines(envText) : {},
        url: transport === "http" ? url.trim() : null,
        headers: transport === "http" ? parseKeyValueLines(headersText) : {},
      };
      const updatedList = await invoke<McpServerInfo[]>("upsert_mcp_server", {
        workspace: workspacePath,
        input,
      });
      setServers(updatedList);
      setNotice(`Saved MCP server "${input.name}".`);
      setName("");
      setCommand("");
      setArgsText("");
      setEnvText("");
      setUrl("");
      setHeadersText("");
      setShowAdd(false);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleImportMcpb() {
    setError(null);
    setNotice(null);
    try {
      const selected = await openDialog({
        directory: false,
        multiple: false,
        title: "Import MCP Bundle (.mcpb)",
        filters: [{ name: "MCP Bundle", extensions: ["mcpb", "dxt"] }],
      });
      if (!selected || typeof selected !== "string") return;
      setBusyKey("mcpb");
      const updatedList = await invoke<McpServerInfo[]>("install_mcpb_bundle", {
        workspace: workspacePath,
        bundlePath: selected,
        scope: effectiveScope,
      });
      setServers(updatedList);
      setNotice("Imported MCP bundle successfully.");
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleRemove(server: McpServerInfo) {
    setBusyKey(server.key);
    setError(null);
    setNotice(null);
    try {
      const updatedList = await invoke<McpServerInfo[]>("remove_mcp_server", {
        workspace: workspacePath,
        scope: server.scope,
        name: server.name,
      });
      setServers(updatedList);
      setNotice(`Removed MCP server "${server.name}".`);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusyKey(null);
    }
  }

  return (
    <section id="settings-mcp" className="settings-section">
      <div className="settings-section-head">
        <h2>MCP Servers</h2>
        <p>
          Connect local <strong>stdio</strong> or remote <strong>HTTP/SSE</strong>{" "}
          Model Context Protocol servers. ORBIT reads{" "}
          <code>~/.orbit/mcp.json</code>, <code>.orbit/mcp.json</code>, and{" "}
          <code>.mcp.json</code> automatically.
        </p>
      </div>

      <div className="settings-row">
        <div className="settings-row-label">
          <strong>Manage servers</strong>
          <span>
            {loading
              ? "Loading MCP servers…"
              : `${servers.length} configured server${servers.length === 1 ? "" : "s"}`}
          </span>
        </div>
        <div className="settings-row-control" style={{ display: "flex", gap: 8 }}>
          <button
            type="button"
            className="secondary-button"
            onClick={() => void loadServers()}
            disabled={loading || busyKey !== null}
          >
            <RefreshCw size={13} />
            <span>Refresh</span>
          </button>
          <button
            type="button"
            className="secondary-button"
            onClick={() => void handleImportMcpb()}
            disabled={loading || busyKey !== null}
            title="Import a .mcpb (or .dxt) MCP bundle"
          >
            <PackagePlus size={13} />
            <span>{busyKey === "mcpb" ? "Importing…" : "Import .mcpb"}</span>
          </button>
          <button
            type="button"
            className="primary-button"
            onClick={() => setShowAdd((v) => !v)}
            disabled={busyKey !== null}
          >
            <Plus size={13} />
            <span>{showAdd ? "Cancel" : "Add server"}</span>
          </button>
        </div>
      </div>

      {showAdd && (
        <div className="skills-create-card">
          <div className="skills-create-grid">
            <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
              <div className="segmented-control" role="radiogroup" aria-label="MCP scope">
                <button
                  type="button"
                  role="radio"
                  aria-checked={effectiveScope === "global"}
                  className={`segmented-btn ${effectiveScope === "global" ? "active" : ""}`}
                  onClick={() => setScope("global")}
                >
                  Global
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={effectiveScope === "workspace"}
                  className={`segmented-btn ${effectiveScope === "workspace" ? "active" : ""}`}
                  disabled={!workspacePath}
                  onClick={() => setScope("workspace")}
                >
                  Workspace
                </button>
              </div>
              <div className="segmented-control" role="radiogroup" aria-label="MCP transport">
                <button
                  type="button"
                  role="radio"
                  aria-checked={transport === "stdio"}
                  className={`segmented-btn ${transport === "stdio" ? "active" : ""}`}
                  onClick={() => setTransport("stdio")}
                >
                  stdio
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={transport === "http"}
                  className={`segmented-btn ${transport === "http" ? "active" : ""}`}
                  onClick={() => setTransport("http")}
                >
                  HTTP / SSE
                </button>
              </div>
            </div>
            <input
              type="text"
              className="skills-input"
              placeholder="Server name (e.g. filesystem, github)"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />

            {transport === "stdio" ? (
              <>
                <input
                  type="text"
                  className="skills-input"
                  placeholder="Command (e.g. npx, uvx, node, /path/to/bin)"
                  value={command}
                  onChange={(e) => setCommand(e.target.value)}
                />
                <input
                  type="text"
                  className="skills-input"
                  placeholder="Arguments (e.g. -y @modelcontextprotocol/server-filesystem /tmp)"
                  value={argsText}
                  onChange={(e) => setArgsText(e.target.value)}
                />
                <textarea
                  className="skills-input"
                  rows={2}
                  placeholder="Optional env vars (one per line: KEY=VALUE)"
                  value={envText}
                  onChange={(e) => setEnvText(e.target.value)}
                />
              </>
            ) : (
              <>
                <input
                  type="text"
                  className="skills-input"
                  placeholder="Server URL (e.g. https://example.com/mcp)"
                  value={url}
                  onChange={(e) => setUrl(e.target.value)}
                />
                <textarea
                  className="skills-input"
                  rows={2}
                  placeholder="Optional headers (one per line: Authorization: Bearer ...)"
                  value={headersText}
                  onChange={(e) => setHeadersText(e.target.value)}
                />
              </>
            )}
          </div>
          <div style={{ display: "flex", justifyContent: "flex-end", marginTop: 10 }}>
            <button
              type="button"
              className="primary-button"
              onClick={() => void handleAdd()}
              disabled={
                busyKey !== null ||
                !name.trim() ||
                (transport === "stdio" ? !command.trim() : !url.trim())
              }
            >
              <span>{busyKey === "add" ? "Saving…" : "Save server"}</span>
            </button>
          </div>
        </div>
      )}

      {notice && <p className="settings-inline-notice">{notice}</p>}
      {error && (
        <p className="settings-inline-notice" style={{ color: "var(--danger, #e5534b)" }}>
          {error}
        </p>
      )}

      {servers.length > 0 && (
        <div style={{ marginTop: 10 }}>
          <button
            type="button"
            className="secondary-button"
            onClick={() => setServersExpanded((v) => !v)}
            aria-expanded={serversExpanded}
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 6,
              fontSize: 12,
              padding: "4px 10px",
            }}
          >
            {serversExpanded ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
            <span>
              {serversExpanded ? "Hide" : "Show"} added servers ({servers.length})
            </span>
          </button>

          {serversExpanded && (
            <div style={{ display: "flex", flexDirection: "column", gap: 8, marginTop: 8 }}>
              {servers.map((server) => (
            <div key={server.key} className="settings-row">
              <div className="settings-row-label">
                <strong style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <span>{server.name}</span>
                  <span style={{ fontSize: 11, opacity: 0.7 }}>
                    {server.transport.toUpperCase()} · {server.scope}
                    {server.source === "claude" ? " · .mcp.json" : ""}
                  </span>
                </strong>
                <span>
                  {server.transport === "stdio"
                    ? `${server.command ?? ""} ${server.args.join(" ")}`.trim()
                    : server.url ?? ""}
                </span>
                {server.status === "connected" && (
                  <span style={{ fontSize: 11, color: "var(--success, #3fb950)" }}>
                    Connected · {server.tools.length} tool
                    {server.tools.length === 1 ? "" : "s"}
                  </span>
                )}
                {server.status === "error" && server.error && (
                  <span style={{ fontSize: 11, color: "var(--danger, #e5534b)" }}>
                    {server.error}
                  </span>
                )}
              </div>
              <div
                className="settings-row-control"
                style={{ display: "flex", alignItems: "center", gap: 8 }}
              >
                <button
                  type="button"
                  className="secondary-button"
                  onClick={() => void handleTest(server)}
                  disabled={!server.enabled || busyKey !== null}
                  title="Connect and list tools"
                >
                  <Plug size={13} />
                  <span>{busyKey === server.key ? "Testing…" : "Test"}</span>
                </button>
                <button
                  type="button"
                  className="secondary-button"
                  onClick={() => void handleToggle(server)}
                  disabled={busyKey !== null}
                >
                  <span>{server.enabled ? "Enabled" : "Disabled"}</span>
                </button>
                {server.removable && (
                  <button
                    type="button"
                    className="secondary-button"
                    onClick={() => void handleRemove(server)}
                    disabled={busyKey !== null}
                    title="Remove server"
                  >
                    <Trash2 size={13} />
                  </button>
                )}
              </div>
            </div>
              ))}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
