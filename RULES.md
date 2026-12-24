# TerraCraft Workflow Rules

## 1. Session Separation
- **Planning & Brainstorming sessions:** Read code, discuss ideas, compare options, review mockups, and write specs (`docs/superpowers/specs/`) or execution prompts. Do **not** implement product code in the same session.
- **Execution sessions:** Always run code implementation in a **fresh new session** so the context window starts clean and focused.
- **Prompt language:** Every execution prompt generated for a fresh session **must be written in English**, following the template in Section 4.

## 2. Memory & Documentation Hygiene
- `memory.md` is the **single connected hub** (Sections 0 to 11). Keep it compact (target <= 200 lines).
- Do **not** create a separate `.md` file for every completed task. Record completed tasks as 1 compact line in `memory.md` (Section 5) so every fresh session sees how tasks connect.
- Only create separate `.md` spec files under `docs/superpowers/specs/YYYY-MM-DD-<topic>-design.md` for substantial features before execution.
- If `memory.md` grows beyond ~250 lines after a full milestone, archive old phase details into `docs/HISTORY.md` and keep `memory.md` lean.

## 3. TerraCraft Engineering Invariants
- **Schema backward compatibility:** Any new field added to `tc-core` structs (`.terracraft.json`) must use `#[serde(default)]` so older projects still load cleanly and remain ready for future Colab headless rendering.
- **Hardware budget:** Target smooth 30 fps preview and low RAM on AMD Ryzen 5 5600G + 16 GB RAM + Radeon Vega 7 iGPU.
- **Verification:** Run `cargo test --workspace` and `cargo build --release` before finishing. Run `cargo test --release --workspace` only when modifying performance-critical render, math, or export paths.
- **Git hygiene:**
  - Never commit `cache/`, `out/`, `*.mp4`, `*.wav`, `*.tmp`, `*.autosave.json`, `.superpowers/`, or untracked large test project files.
  - If tests or release build fail, **do not commit**; report the exact error.
  - If `git push` fails, report the exact error; **never force-push**.

## 4. Execution Prompt Template (English)

Use and adapt this template for every fresh execution session:

```text
Read memory.md fully first (sections 0 to 11) before touching any code.
Current task: <id> <title>. Roadmap: <position, section 10>. Owner check: <status, section 11>.
Before Step 0, restate the task in 1-2 lines and list the earlier items it depends on.

GOAL: <what the owner should be able to do after this task>
SPEC: <SPEC file path = only source of truth, or "none">
BEHAVIOR:
1. <testable behavior point, including edge cases and undo/redo>
2. <...>
OUT OF SCOPE: <what must not change>
CHOSEN UI: <approved mockup option, or "no UI change">

STEP 0 (read-only audit): <what files/modules to inspect>. Report findings; if anything contradicts this prompt, stop and ask.
STEP 1+: implement in small steps; the project must compile after each one.

VERIFY: add tests for BEHAVIOR; run `cargo test --workspace` (and `cargo test --release --workspace` if touching render/export/perf paths), all must pass.
FINISH:
- Give a manual check list (about 3-5 items) for the owner, in plain Indonesian.
- Update memory.md (header date, sections 5, 6, 8-11 as needed), keeping it compact.
- Run `cargo build --release`; confirm `target/release/terracraft.exe` is newly built (file timestamp).
- `git add -A`, commit "<id>: <title>", `git push`. If tests or build fail, do not commit; report it. If push fails, report the exact error; never force-push.
- Never commit `cache/`, `out/`, `*.mp4`, `*.wav`, `*.tmp`, `*.autosave.json`, `.superpowers/`, or untracked large project/asset files.
```
