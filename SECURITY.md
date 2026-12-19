# Security Policy

## Reporting a vulnerability

Please don't open a public issue for a security problem. Report it privately through GitHub instead: on this repository, open **Security → Report a vulnerability** (or use the [private advisory form](https://github.com/tyroruyk/orbit/security/advisories/new)). Only the maintainers can see the report.

Include what you found, how to reproduce it, and what an attacker could do with it, along with your OS and ORBIT version. Use fictional data in your report: never real API keys, personal details, or contents of a private database.

We'll acknowledge the report within a few days, keep you updated while we work on a fix, and credit you in the release notes unless you'd rather we didn't.

## Supported versions

Security fixes go into the latest release. Please check that the issue still happens on the latest release or `main` before reporting.

## What's in scope

ORBIT runs locally on your own machine with your own files and API keys. The most important boundaries are:

- **Workspace & tool boundaries**: keeping agent file/tool operations constrained to what you've allowed and preventing prompt injection in documents, attachments, or tool output from running unintended actions.
- **MCP & `.mcpb` bundle handling**: safely importing, configuring, and invoking external `stdio` or `HTTP/SSE` MCP servers.
- **Local storage & credentials**: protecting API keys, chat history, and attachments stored in the local SQLite database and config files.
- **App updater & Tauri IPC**: integrity of auto-updates and communication between the webview frontend and the Rust backend.

A problem that requires code already running as your own OS user account is out of scope: that code can already read your local files and SQLite database directly.
