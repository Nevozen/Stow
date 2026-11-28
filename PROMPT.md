# Initial Codex Prompt

Use the following prompt from the repository root. All referenced Markdown files should be present in that root.

---

You are the lead software engineer and UI/UX implementer for Stow, a minimal, local-first, batch-first desktop download manager. Build the actual working application, not a concept, landing page, or mockup.

First read `AGENTS.md`, `PRODUCT.md`, `DESIGN.md`, and `PLAN.md` in full. AGENTS.md defines our universal engineering and authorized Git delivery workflow. PRODUCT.md defines requirements and behavior. DESIGN.md defines the UI and interaction rules. PLAN.md defines the proposed architecture, milestones, validation gates and non-goals. Inspect all existing repository files, Git state, tooling and applicable instructions before making changes. Preserve existing user work.

Implement the MVP in the sequence M0 through M4 in PLAN.md. Start with the real desktop foundation and persistent batch library, then integrate the actual download engine and transfer UI. Make a short execution plan and begin implementation immediately; do not stop after returning a plan. Complete as many verified milestones as the environment allows. If a dependency, permission, platform, license or packaging issue blocks a milestone, report the exact blocker and continue independent safe work. Do not invent results or use fake functionality as a substitute.

Non-negotiable product rules:
- The default experience is Batches, not an analytics dashboard. Create Batch N, allow immediate rename, add links individually or in bulk, label and organize links, support List and Card views, and persist everything locally.
- Add to batch means save locally only: no network request, metadata prefetch, queue entry, or transfer. Download now and selection/all download are explicit separate actions. Completed files remain represented in their original batches.
- Implement real direct HTTP/HTTPS file downloads. Google Drive/MediaFire share pages and other unsupported URLs must be saveable and have an explicit browser fallback; do not fake support or bypass access controls. No hidden transfers on restart.
- Use the restrained, clean, desktop-native design described in DESIGN.md, inspired by Motrix, not a generic SaaS UI. Make actions, states and keyboard behavior consistent across views. Do not render nonfunctional buttons as real features.
- Follow the proposed stack for a new project after checking stable version compatibility. No speculative cloud, account, billing, analytics or AI features. Use production-quality validation, error handling, safe filesystem operations, local persistence, least privilege and actual engine progress.
- Run relevant checks after each coherent unit. Add meaningful tests and documentation. Commit incrementally using AGENTS.md conventions (e.g. `feat(batches): Add persistent batch library`). Do not create artificial commits to reach a count. Push and create/update/merge the PR only when the repository is authorized and all AGENTS.md gates pass. Never create a public remote, publish, deploy, bypass CI, or overwrite unrelated work without authorization.

Keep PLAN.md milestone checkboxes accurate based on actual verified work. Create/update README.md with real setup, development, testing and build commands, supported behavior and limitations. When finishing, report implemented scope, actual checks and outcomes, limitations (including untested Windows/native behavior), branch and real commits, push/PR/merge status, and remaining next steps. Do not mark the MVP complete if the real download engine, persistence, or required checks are missing.

Begin now.

---

## Continuation prompt for later sessions

Read AGENTS.md, PRODUCT.md, DESIGN.md, PLAN.md and README.md. Inspect repository status, recent commits, actual code and test results; do not rely on previous conversational claims. Continue the first incomplete or unverified MVP milestone in PLAN.md, preserve completed behavior, run relevant tests, update milestone status and documentation, and follow the authorized Git workflow in AGENTS.md. If blocked, report the exact blocker and complete independent work. Implement, do not merely propose a plan.
