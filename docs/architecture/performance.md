# Runtime performance baseline

## Debug vs release

Local Debug/LLDB launches (`opt-level=0`, often `RUST_LOG=...botflow=debug`) are much slower than production. There is **no separate debug execution algorithm** — the same scheduler runs in both profiles.

**Before treating remaining latency as code debt:**

1. Time the same workflow with `cargo run --release -p botflow-app` (no debugger).
2. Compare wall-clock to a Debug launch of the same flow.
3. Optimize against the release number; debug overhead is expected.

## What we optimize in-tree

- Continuous DAG scheduling (no wave barrier)
- Fewer JSON/credential clones on the hot path
- Shared HTTP clients on integration nodes
- In-process TTL cache for credentials/workflows
- RabbitMQ for worker job dispatch (reliability / pickup latency vs Mongo poll — not single-run desktop latency)
