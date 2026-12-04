# Security Discussion Pack: Flow Platform and the AI/MCP Door

**Who it is for:** IT, Risk, Product, and the Data Api / MCP team.

---

## 1. The meeting at a glance

**Purpose:** Agree what Flow protects automatically, what people must own, and what we decide before AI assistants get wider access to client and book data.

---

## 2. Key terms in one line each

- **Flow:** our workflow platform. It builds and runs workflows and publishes APIs.
- **MCP:** the standard way AI assistants (such as Claude or ChatGPT) call approved tools. Think of it as the AI’s front door.
- **Data Api / DataMart:** the published data service and the read-only data store behind it.
- **SSO:** one company login for many systems. **MFA:** password plus a phone or app code.
- **Secrets:** stored passwords and keys. **Vault:** where they are kept encrypted.
- **Blast radius:** how much damage one stolen item could do.
- **POPIA / FAIS:** the privacy and financial-advice rules that govern client data.
- **Fail closed:** when unsure, deny. Refusing is better than leaking.

---

## 3. Discussion topics

### Topic 1: Why we are here

**Plain English.**

- Attackers now target what everything else trusts: login providers, security certificates, encrypted web traffic, software packages
- We hold passwords, workflow logic, run data and client data
- AI tools are about to reach some of that data
- Today we decide what the platform handles, what people must handle, and what must be settled before AI access widens

**Technical.**

- Backdrop: identity-provider breaches, certificate abuse, HTTPS interception, dependency and package vulnerabilities
- Local exposure: stored secrets, workflow definitions, workflow run inputs/outputs, session tokens, MongoDB data, client/book data via MCP

---

### Topic 2: What we protect, and what a breach could cost

**Plain English.**

- Four kinds of valuables: keys and passwords; login tokens and machine access; workflows and published APIs; personal client information
- Personal client information must never leave through the AI path
- Test question: if a login token, the master encryption key, or an HTTPS certificate were stolen, what could we shut off in under 15 minutes, and who would do it?

**Technical.**

- Secrets (credential vault), session tokens/JWTs, API Integration clients
- Workflow definitions, published API projects, MCP tool catalogue
- POPIA-sensitive personal fields (scrubbed on every AI response)
- Workflow run inputs/outputs and MongoDB data

---

### Topic 3: Who gets in (identity and access)

**Plain English.**

- People sign in with a username or, better, company single sign-on (**SSO**) plus a second factor (**MFA**)
- Systems get limited “machine” accounts that say which APIs they may call
- Partners get mapped access; nobody can “act as advisor X”
- Every call is also checked against the caller’s branch; if unclear, the answer is no

**Technical.**

- People: local accounts exist; preferred path is company SSO (Azure AD planned after the pilot) → Flow session. MFA is enforced at the identity provider, not inside Flow.
- Machines: API Integration clients with scoped permissions.
- Partners: mapping plus contract plus permissions. No impersonation shortcut.
- Levers: project access rules, per-call branch access filter (fail closed), optional named pilot allowlist (empty = normal Flow access only).
- Tokens: short lifetime, refresh, fast revoke.
- MCP tools inherit the caller’s permissions (read, execute, invoke).

---

### Topic 4: What the internet can reach

**Plain English.**

- Only the front doors face the internet: secure API, MCP, published Data Api
- Databases, queues, DataMart and workers stay private
- Admin tools run only from internal, desktop or VPN-controlled machines

**Technical.**

- Public: HTTPS API, MCP, published Data Api (no studio admin).
- Private: databases, message queues, DataMart, workers. Admin UI never on the public internet.
- Headless server for runtime, desktop studio for building.
- CORS origin allowlist, security headers, HTTPS handled in front of the app.
- Edge protection against flooding (infra-owned).

---

### Topic 5: The AI door (MCP, Data Api, API)

**Plain English.**

- The AI never touches the database; it uses a short list of approved tools
- Each request: branch check, then privacy scrub, then answer
- No “export everything”; no identity, contact or account details
- MCP is the main route; the normal API is the supporting one

**Technical.**

- Flow: fixed tool → branch access check → POPIA scrub → response.
- Hard fences: no raw DB access or arbitrary SQL, no export-all (page-size and bulk caps), no identity/contact/account fields.
- Domains switch on/off per project: clients, holdings, securities.
- Pilot test set: adversarial questions covering refuse, empty and not-found cases. Prompt-injection and tool-misuse testing is manual today.
- Only approved AI models; human approval steps for risky actions; discovery metadata for secure connectors.

---

### Topic 6: Secrets, software supply chain, certificates

**Plain English.**

- Passwords are stored encrypted; workflows point to them, never contain them; logs are scrubbed
- The master key unlocks them, so it needs a backup and two people who can recover it
- Third-party software and certificates need an owner, a patch timeline, and a plan for a compromised issuer

**Technical.**

- AES-GCM encryption at rest with a server key; credential references only in workflow JSON; redaction in logs and SSE streams.
- Rotation = change the secret and re-attach it. Master key backup / dual custody.
- Dependency and image vulnerability scanning with agreed patch timelines; vetted package sources; signed deploy packages; host/OS patching.
- Certificate inventory, renewal, and revoke/replace playbook for CA or identity-provider compromise.
- Not a goal: encrypting every field beyond the vault.

---

### Topic 7: Limits and kill switches

**Plain English.**

- Heavy use is slowed, request size is capped, stuck work times out, and unsafe outbound calls are blocked
- If something looks wrong we can switch off a data area, an API project, MCP, or individual users

**Technical.**

- Rate limits: MCP now; confirm wider API coverage
- Caps: page size, request/response size, concurrency
- Timeouts on steps and runs
- Outbound HTTP to private networks blocked (production setting)
- Webhook auth/signing where configured
- Kill switches are config flags with written emergency steps

#### Starter alert thresholds

| Signal | Threshold | Action |
|---|---|---|
| Repeated denials | 20 or more `NOT_FOUND` / `PERMISSION_DENIED` per principal in 15 min | Review for credential misuse |
| Bulk search | 50 or more `search_clients` per principal in 10 min | Rate-limit and investigate |
| Timeouts | 5 or more `BACKEND` per tool in 5 min | Check SQL pool and Data Api DB → DataMart |
| Audit failure | Any `AUDIT_FAILED` (fail-closed) | Page on-call; requests are blocked |
| Kill switch | Domain flag off unexpectedly | Confirm it was intentional |

---

### Topic 8: Seeing problems early (logging and monitoring)

**Plain English.**

- Changes, runs and AI calls leave a trail
- If the audit trail cannot be written, the request is refused
- Pilot rule: review logs every day for the first two weeks after the first tenant is enabled

**Technical.**

- Audit log for changes and runs; Data Api audit with refuse-if-unwritable
- Health endpoints; metrics/tracing can be added; SIEM feed (ops)
- Gap: unusual branch or search-volume detection is defined but not automated

---

### Topic 9: Continuity and incidents

**Plain English.**

- We need backups plus the master key; without it, backups cannot unlock stored passwords
- We practice restores
- In an incident: cut access, switch services off, replace certificates, communicate
- Dev, UAT and Prod never share logins or keys

**Technical.**

- Backups with restore drills; workflow export is portable, but secrets need the master key
- Environments separated by ops policy
- Runbooks needed: login-provider, certificate, token and master-key compromise
- Not MVP goals: hard isolation between every tenant; exactly-once external actions

---

## 4. Pilot go / no-go gates

- [ ] Data Api database created and loaded
- [ ] POPIA / FAIS sign-off on scrub rules
- [ ] Named pilot allowlist set
- [ ] Connector smoke tests passed and filed
- [ ] Alerts wired to a real destination with an owner
- [ ] Daily log review scheduled for the first two weeks
- [ ] Kill-switch steps written and tested

---

## 5. Honest gaps and non-goals

**Open items to be candid about:**

- Prompt-injection testing is manual
- Wider (non-MCP) API rate limits need confirming
- Volume-anomaly detection is not automated
- SIEM and central metrics are not yet confirmed
- Dev/UAT/Prod separation, patching and signed deploys rely on ops policy, not the product

**Deliberate non-goals for the MVP:**

- Hard isolation between every tenant, beyond access checks
- Exactly-once external side effects
- Encrypting every field beyond the vault

---

## 6. Reference checklist (what the system covers)

### 1. Authentication and access control

- Session tokens and API Integration clients (used by API and MCP)
- Role permissions; MCP tools inherit the caller’s
- API project access mapping; branch access per call (fail closed)
- Named pilot allowlist (empty = normal Flow access only)
- Local accounts exist; SSO / Azure AD planned after pilot; MFA set at the identity provider
- External/partner access model; token revoke, short lifetime, refresh
- Quarterly access reviews

### 2. Infrastructure and surfaces

- Headless server vs desktop studio; CORS allowlist; security headers; HTTPS in front of the app
- Certificate inventory, renewal, compromise playbook
- Internal vs external split; admin UI, databases and queues never public

### 3. Secrets and data protection

- Encrypted credentials (master key needed); references only in workflows; redaction in logs and live streams
- POPIA scrub on AI responses; isolated Data Api DB with read-only DataMart
- Credential rotation; master key backup and dual custody

### 4. AI / MCP / API

- Fixed tool catalogue, no arbitrary SQL; discovery metadata for connectors
- Domains on/off (clients, holdings, securities); adversarial pilot question set
- Approval steps for risky actions; approved model list; prompt-injection tests
- Vendor AI retention agreement; company SSO into MCP connectors (after Flow SSO)

### 5. Gatekeeping and runtime safety

- MCP rate limiting; step/run timeouts; concurrency cap; size bounds; page-size and bulk caps
- Block outbound calls to private networks; webhook signing; edge flood protection; wider API rate limits (confirm)

### 6. Logging, monitoring, early notification

- Audit log; Data Api audit with refuse-if-unwritable; alert definitions; alert destinations
- Health endpoints; central metrics; SIEM feed; unusual-volume detection (who automates?)

### 7. Supply chain and platform integrity

- Vulnerability scanning; vetted package sources; signed deploy packages; server/OS patching

### 8. Continuity, environments, incident

- Backups and restore drills; workflow export; Dev/UAT/Prod separation; kill switches; incident runbooks

### 9. Compliance and human gates

- POPIA / FAIS sign-off; named pilot users; DBA database creation; smoke-test results filed; threat model reviewed whenever new tools ship (agree a cadence)

---

## 7. Threat model summary

**Assets:**

- Credential secrets
- Workflow definitions
- Workflow run inputs/outputs
- Session tokens
- MongoDB data

**Trust boundaries:**

- UI ↔ API: HTTPS, CORS allowlist, session/JWT
- Runtime nodes ↔ external network: SSRF controls
- Workflow JSON must never embed raw secrets

**Controls:**

- AES-GCM credential encryption
- Log and SSE redaction
- Bounded payloads, timeouts and concurrency
- Webhook auth/signing
- Audit trail for changes and runs
- AI tool allowlists and approval nodes (M10)

**Non-goals (MVP):**

- Multi-tenant hard isolation beyond access checks
- Exactly-once external side effects
