# Security discussion — agenda + system checklist

**Audience:** IT / risk / product for Otto1890 Flow (platform) and Data Api / MCP (AI door)  
**Companion:** [threat-model.md](./threat-model.md), [production.md](./production.md), [../data-api/business-brief.md](../data-api/business-brief.md), [../data-api/alerts.md](../data-api/alerts.md)

---

## Part A — One-page discussion deck outline

### Slide 1 — Why we are here
- Industry backdrop: login-provider breaches, certificate abuse, HTTPS interception, software package vulnerabilities
- Local stake: passwords and keys, workflows, run data, client/book data via MCP (the AI tool channel)
- Goal: what Flow manages, what humans own, what we decide before wider AI enablement

### Slide 2 — Assets & blast radius
- Secrets (stored passwords and keys), login tokens, and machine API clients
- Workflow definitions + published API projects / MCP tool catalogue
- POPIA-sensitive personal fields (must never leave via AI path)
- Ask: if a login token, master encryption key, or HTTPS certificate is stolen — what do we shut down in under 15 minutes?

### Slide 3 — Identity & access (call level)
- People: username / **SSO** (single sign-on — one company login) / **MFA** (multi-factor authentication — password plus phone or app) via the company identity provider → Flow session
- Machines: API Integration clients with limited permissions (who may call which APIs)
- External company / partner access: how their users map in; no “act as advisor X” shortcut
- Call lever: project access rules + branch access filter + optional named pilot allowlist
- Discussion: when to connect Microsoft Azure AD (company directory) for SSO; require MFA at the identity provider; how often we review who still has access

### Slide 4 — Surfaces: public vs private
- Public / internet-facing: HTTPS API, MCP, published Data Api — **no studio admin**
- Private / internal only: databases, message queues, DataMart, workers
- Admin tools only on internal / desktop / VPN-controlled hosts
- Discussion: network diagram + who owns HTTPS certificates and renewal

### Slide 5 — AI / MCP / API use cases
- Controlled door: fixed tools → branch access check → privacy scrub → answer
- Hard fences: no raw database access, no export-all, no identity/contact/account fields
- Supported paths: MCP (AI assistants) primary; normal HTTP API as supporting path
- Use cases in / out of pilot (clients, holdings, securities)
- Discussion: POPIA / FAIS sign-off; named pilot users; when the allowlist can be widened

### Slide 6 — Secrets, supply chain, certificates
- Vault: credentials encrypted at rest; workflows store references, not raw passwords; secrets stripped from logs
- Packages / images: scan for known vulnerabilities and agree patch timelines
- Certificates: issue, renew, and revoke if the certificate authority or login provider is compromised
- Discussion: who rotates secrets; emergency revoke of all API clients and MCP users

### Slide 7 — Limits, gatekeeping, runtime
- Rate limits (slow down heavy use), page-size caps, timeouts, concurrency limits
- Block unsafe outbound calls; only approved AI models; human approval where AI can take risky actions
- Kill switches: turn off a data domain, disable an API project / MCP, remove users
- Discussion: alert thresholds → security monitoring / person on call (see alerts.md)

### Slide 8 — Logging, insights, early notify
- Audit trail: changes, runs, MCP calls, Data Api audit log
- Signals: repeated access denials, bulk search, timeouts, audit failure (prefer refuse over leak)
- Health checks and operational metrics
- Discussion: where alerts go, who gets paged, who reviews logs daily in pilot

### Slide 9 — Continuity & incident
- Backups plus the master key needed to unlock stored credentials; practice restores
- Incident: revoke tokens/clients, disable domains, revoke certificates, communicate
- Keep Dev / UAT / Prod logins and keys separate — never shared
- Discussion: how much data we can afford to lose if something fails; how quickly we must be back online; who can turn services off in an emergency

### Slide 10 — Ask of the room
1. Approve discussion scope (platform + AI door)
2. Assign owners for Part B topics
3. Confirm pilot gates (database ready, POPIA sign-off, connector smoke tests, alerts wired)
4. Schedule access review + supply-chain / certificate playbook follow-ups

---

## Part B — Discussion checklist (what the system covers)

### 1. Authentication & access control

| Item | Notes |
|---|---|
| Session login tokens / API Integration clients | Used for API + MCP |
| Role permissions (read, execute, invoke, …) | MCP tools inherit the caller’s permissions |
| API project access mapping | Who may call which project |
| Branch access per call | Fail closed — deny if unclear |
| Named pilot allowlist | Empty = rely on normal Flow access only |
| Username / password local accounts | Exists for Flow; preferred path is company SSO |
| **SSO** (single sign-on) / Azure AD | One company login into Flow — planned after pilot |
| **MFA** (multi-factor authentication) | Password plus phone/app — set at the identity provider, not inside Flow |
| External company / partner access model | Mapping + contract + permissions |
| Token revoke / short lifetime / refresh | How long logins last; how to cut them off fast |
| Quarterly access reviews | Confirm who still needs access |

### 2. Infrastructure & surfaces

| Item | Notes |
|---|---|
| Headless server vs desktop studio split | Server for runtime; desktop for building |
| Allowed browser origins (CORS) | Trust boundary between UI and API |
| Security headers on responses | Browser hardening |
| HTTPS / secure transport | Handled in front of the app; traffic encrypted in transit |
| Certificate inventory, renewal, compromise playbook | Infra / security ops |
| Internal vs external network split | What is internet-facing vs private |
| Admin UI not on public internet | Policy + network |
| Databases and queues not public | Deploy + firewall |

### 3. Secrets & data protection

| Item | Notes |
|---|---|
| Credentials encrypted when stored | Needs master encryption key |
| No raw secrets in workflow definitions | Credential references only |
| Secrets stripped from logs and live run streams | |
| POPIA scrub on AI responses | Remove sensitive personal fields |
| Isolated Data Api database; DataMart read-only | Architecture |
| Credential rotation | Change secrets and re-attach them |
| Master key backup / dual custody | Ops |
| Encrypt every field beyond the vault | Not a current goal |

### 4. AI / MCP / API

| Item | Notes |
|---|---|
| Fixed MCP tool catalogue (no arbitrary SQL) | Only approved tools |
| Discovery metadata for secure connectors | How assistants find and auth to `/mcp` |
| Domains on/off (clients / holdings / securities) | Project settings |
| Adversarial pilot question set | Test refuse / empty / not found cases |
| Approval steps for risky AI actions | Human gate where needed |
| Approved AI model list | Only allowed models |
| Prompt-injection / tool-misuse tests | Pilot is manual today |
| Vendor AI data retention / legal agreement | Legal / procurement |
| Company SSO into MCP connectors | After Flow SSO / Azure AD |

### 5. Gatekeeping & runtime safety

| Item | Notes |
|---|---|
| MCP rate limiting | Slow down abuse or runaway assistants |
| Timeouts on steps and runs | |
| Cap concurrent work | Default limit |
| Block unsafe outbound HTTP to private networks | Production setting |
| Bounded request/response sizes | |
| Data Api page-size / bulk caps | Refuse oversized “export everything” asks |
| Webhook authentication / signing | Where configured |
| Edge protection against flooding attacks | Infra |
| Broader API rate limits (beyond MCP) | Confirm coverage |

### 6. Logging, monitoring, early notification

| Item | Notes |
|---|---|
| Audit log for changes and runs | |
| Data Api audit + refuse if audit cannot be written | Prefer refuse over leak |
| Alert signal definitions | See alerts.md |
| Alert destinations (email / Teams / pager) | Pilot checklist item |
| Health endpoints | Is the service up? |
| Central metrics / tracing | Can be added |
| Security monitoring (SIEM) feed | Ops |
| Unusual branch / search volume detection | Defined; who automates it? |

### 7. Supply chain & platform integrity

| Item | Notes |
|---|---|
| Software dependency / vulnerability scanning | Org / CI ownership |
| Locked / vetted package sources | Org standard |
| Signed deploy packages | |
| Server / OS patching | Host ownership |

### 8. Continuity, environments, incident

| Item | Notes |
|---|---|
| Backups and recovery | How much data we can afford to lose; how quickly we must be back online; practice restores |
| Workflow export | Definitions portable; secrets need the master key |
| Environment separation (Dev / UAT / Prod) | Must be ops policy |
| Kill switch (domain / project / users) | Config flags; written emergency steps |
| Incident steps (login provider / certificate / token / master key compromise) | |
| Hard isolation between every tenant | Not an MVP goal today |
| Guarantee every external action runs exactly once | Not an MVP goal today |

### 9. Compliance & human gates

| Item | Notes |
|---|---|
| POPIA / FAIS sign-off on scrub rules and AI views | Human gate before wider enablement |
| Named pilot users confirmed | |
| DBA create/refresh Data Api database | |
| Connector smoke-test results filed | Claude / ChatGPT |
| Keep the threat model current when new tools ship | Agree a review cadence |

---

## Part C — Suggested owners (fill in the room)

| Area | Suggested owner | Name |
|---|---|---|
| Identity provider / **SSO** (single sign-on) / **MFA** (multi-factor) | Identity / IT | |
| HTTPS certificates / internet edge | Infra / network | |
| Flow platform security controls | Otto1890 Flow eng | |
| Data Api access / privacy scrub / audit | Data Api eng + DBA | |
| Alerts → person on call | Ops | |
| POPIA / FAIS | Risk / compliance | |
| AI vendor data / legal agreement | Legal / procurement | |
| Access reviews | Security + product | |
| Incident / kill-switch steps | Ops + eng lead | |

---

## Part D — Immediate asks (from this discussion)

1. Walk Part B topics; accept as-is, change policy, or schedule work.
2. Assign names in Part C.
3. Do not widen MCP beyond named users until POPIA sign-off + alerts destinations are live.
4. Schedule follow-ups: company SSO / Azure AD design; certificate / login-provider compromise playbook; software vulnerability scanning ownership.
