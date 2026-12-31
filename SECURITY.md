# Security Policy

## Scope & Safety Model

LoadCompass is designed around strict operational and data-handling boundaries:

1. **Zero Credential Persistence**:
   - Runtime authentication headers are referenced solely by `LC_*` environment variable names (`headers_from_env`).
   - Secret values are read in memory only when executing requests and are never written to `plan.json`, `review.md`, `execution.json`, `metrics.json`, `diagnosis.json`, or `report.html`.
   - Literal credentials, external `$ref` links, URI schemes, and path traversal sequences are rejected during offline plan validation.
2. **Staged Execution Boundaries**:
   - L0 (`demo`, `observe`, `collect`), `traces`, `profile`, `merge`, `diagnose`, `report`, `compare`, and `mcp` are strictly read-only or pure-offline and never send business load or modify cluster resources.
   - `lc quick`, `lc run`, and `lc discover` default to loopback origins (`localhost`, `127.0.0.1`, `[::1]`) only.
   - Remote non-production execution requires an explicit matching `--allow-remote-host`, rejects production environment aliases (`prod`, `production`, `prd`, `live`), enforces stricter rate/concurrency/total caps, and mandates active stop guards (`--max-error-rate`, `--max-stale-seconds`).
   - All HTTPS, HTTP/2, HTTP/3 (QUIC), SSE, and WSS WebSocket traffic uses pure-Rust `rustls` with strict certificate verification (`--ca-cert <PEM>` only appends explicit non-production roots and never disables verification).
   - L2/L3 write and full-chain runs additionally require 6-domain isolation declarations, pre-flight misrouting and late-callback rejection probes, graceful drain, automatic cleanup, and zero-residue verification.
3. **Offline Self-Contained HTML Reports**:
   - Every generated HTML report enforces `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'`, contains zero JavaScript and zero external assets, and HTML-escapes all dynamic text.
4. **Trusted Local Inputs**:
   - Live read-only collection (`lc collect`, `lc traces`, `lc profile`, and optional `lc discover` server guards) either queries explicit `--telemetry-url` / `--backend-url` endpoints or invokes local `kubectl` with the user-provided kubeconfig. Only use trusted kubeconfig files and explicitly authorized read-only contexts.

## Reporting a Vulnerability

- **Do not** open a public issue containing exploit details, credentials, internal hostnames, or cluster outputs.
- Report suspected security issues via [GitHub Private Vulnerability Reporting](https://github.com/huahill/load-compass/security/advisories/new) or directly to the repository maintainer via a private channel.
- Please include:
  - Affected command, module, or file path;
  - Minimal synthetic reproduction steps (no real cluster data or credentials);
  - Expected vs. observed security boundary behavior.
