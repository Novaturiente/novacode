# Changelog

All notable changes to novacode. Versions follow [semantic versioning](https://semver.org); before 1.0, a minor version can change default behaviour. Releases before 0.3.0 have generated notes on the [releases page](https://github.com/Novaturiente/novacode/releases).

## [0.13.1] - 2026-12-21

### Fixed

- Model aliases (`gpt-luna`, `gpt-sol`, `gpt-astra`, `gpt-terra`) no longer resolve to newer specialised variants such as `gpt-6-luna-healthcare`, which Codex with a ChatGPT account rejects (the memory observer failed with "model is not supported"). An alias now picks the newest plain id; variants win only when no plain id exists.
- `claude-fable-5-2` sessions no longer fail after compaction with "Invalid `signature` in `thinking` block": the model now gets the thinking block-binding setting, so stale thinking blocks are dropped.

## [0.13.0] - 2026-12-09

### Added

- A turn now waits for the network instead of failing: when a request still fails with a network error after the usual retries and the provider's host takes no connection, novacode shows `network down: waiting for <host> (Esc to stop)`, checks again every 5–30 s with no time limit, and retries once the host answers.
- Codemode `api(...)`: one call lists the tool groups, shows a group's signatures (an index when large), finds a tool by name in any spelling, or searches with `{query, namespace?}`.
- ACP `session/fork`: editors can fork a session (the current branch is copied under a new id).
- JSON Schemas for `settings.json` and `mcp.json` in `schemas/`; add `"$schema"` for editor validation and completion. New config files get the line, and `novacode doctor` accepts it.
- Local Markdown image links in finished replies are drawn inline in Kitty, iTerm2 and Sixel terminals (at most 20 rows); elsewhere the text stays.
- The idle status line shows the last reply's age after a minute (`ready · last reply 5m ago`).
- OSC 7577 program resume: in terminals that set `OSC7577_TOKEN`, novacode reports `novacode -r <id>` (with model and tool-limiting flags as typed) so the terminal can bring the session back after a restart.
- A notice when OpenAI drops replayed reasoning (`OpenAI dropped N reasoning items: <reason>`), shown when the count rises.

### Changed

- `/resume`, `--continue` and the ACP session list no longer show subagent sessions.
- `find` and `grep` globs: `*` no longer crosses folders (`src/*.rs` matches direct children only); `**` still does.
- Codemode tool names match loosely (`tools.Bash`, `mcp.GH.searchIssues`) when exactly one tool fits, and `searchTools` ranks with BM25.
- Pickers (`/resume`, `/model`) rank exact substring matches ahead of scattered ones.
- Sending a message while `bash` waits on a long command moves the command to the background, like Ctrl+Alt+B.
- Provider extensions can return the error kind `network` with an optional `host`.

### Fixed

- Closing the terminal (SIGHUP) or `kill` (SIGTERM) now ends the session cleanly in the TUI and in background mode: processes and subagents are stopped instead of left running.
- MCP servers that echo request ids as strings no longer time out; MCP images are resized like `read` images; MCP tools whose input property names providers reject are skipped with a warning.
- Chat Completions `finish_reason: "error"` and gateway errors such as "connection was reset" are retried instead of ending the turn.
- Gemini: a blocked prompt fails with its reason instead of being retried; `MALFORMED_RESPONSE` is retried.
- OpenAI Responses: replayed tool calls carry `status: "completed"`, so GPT-6.2 keeps earlier reasoning.
- An image the provider rejects is replaced by a note and the request sent again, instead of failing every later request.
- Hook commands are killed with their child processes on timeout or cancel.
- `wl-copy` gets `--type text/plain`, so clipboard managers keep copied code.

## [0.12.1] - 2026-12-01

### Fixed

- Copying from the chat on macOS now reaches the clipboard. Copy also runs `pbcopy`, since Terminal.app ignores the OSC 52 escape and iTerm2 honours it only when clipboard access is allowed.

## [0.12.0] - 2026-11-22

### Added

- GPT-6.2 Sol and GPT-6.2 Astra in the model catalog (refreshed from models.dev). Thinking `off` moves to `low` on them, since they reject it.
- Resuming a session whose folder was moved or deleted asks whether to continue here, fork it into the current folder (new id, original kept), or cancel. Headless runs print a warning and continue.
- Codex context windows come from the backend's own model list (fetched in the background, at most daily) instead of the API catalog, which said 1.05M for models Codex serves with less. Compaction now starts in time on Codex.

### Changed

- OpenAI Responses and Codex requests send the system prompt as the first `developer` message instead of `instructions`. GPT-6.2 puts `instructions` after the conversation, so the system prompt never hit the prompt cache.
- MCP results: binary blobs and audio are saved under `~/.novacode/spill` and the model gets the path, instead of inline base64; text blobs are decoded; resource links become one line.
- `-p` runs no longer run the memory observer, so they add no reflections to project memory.
- `sessions.cleanupDays` (default 14) now also deletes sessions run in the temp folder and old files in `~/.novacode/spill`. Real work done in `/tmp` is deleted after the cutoff.

### Fixed

- A `read` of a file that a sibling call in the same message creates (for example a screenshot) no longer fails with "does not exist": it runs after that message's other calls.

## [0.11.3] - 2026-11-21

### Fixed

- The trust prompt no longer comes back on every start. `.venv`, `node_modules` and `__pycache__` folders are left out of the project config fingerprint, like `.git`. Config past the size caps keeps its trust instead of always counting as changed. The home folder never asks, since its `.novacode` is the global config.

## [0.11.2] - 2026-11-21

### Fixed

- Account rotation no longer detours through an account whose login failed on every request, which printed a "switched to account" notice each time. A failed login is skipped until `/account` picks it again.
- An account that answers loses its saved "exhausted" mark, so an early limit reset takes effect at once. `/account` also clears the picked account's mark.

## [0.11.1] - 2026-11-18

### Changed

- Long code lines in replies wrap at the exact column instead of at spaces, so a copied line keeps its spacing.

### Fixed

- Selecting text with the mouse no longer copies the `▏` gutter of code blocks and tool output, and a wrapped code line is copied as one line. Terminal-native selection (Shift+drag) and tmux copy mode still include the gutter.
- A subagent with running processes holds its report until they end (or 5 seconds after its last turn) instead of reporting early; it gets one nudge and is not flagged as stalled meanwhile.
- In codemode, an unknown tool name with no close match now lists the agent's tools.
- The quota cache is written without a `.bak` file, which fixes a race between novacode processes.

## [0.11.0] - 2026-11-17

### Removed

- Super mode (`--super`, only in `--features super` builds) and everything built only for it: the `super.*` settings, the Tasks tab, `/watch`, `/dismiss`, `say` message blocks, the task edit fence (`NOVACODE_EDIT_RULE`) and the task variables (`NOVACODE_TASK*`, `NOVACODE_SUPER_DIR`). Leftover `super.*` keys in `settings.json` are now reported as unknown settings; delete them. `faux/script` reads only `NOVACODE_FAUX_SCRIPT` now (`NOVACODE_FAUX_SCRIPT_DIR` is gone).

## [0.10.0] - 2026-11-15

### Added

- Memory recall per prompt: after each prompt, saved memories that share at least two of its words (one for a one-word prompt; `deploy` also finds `deploys`) are added after it, up to 5, each once per session. A local search with no model call; recalled items count as used, so the start-of-session index now ranks by use. See [context](docs/context.md#cross-session-memory).
- Loud account notices: an automatic account switch shows a bold full-width line (`claude: switched to account work`) with the reason below. When every account of a provider is out, a red line says to switch provider with `/model`, followed by each account's reset time and the other providers you are logged in to.

### Changed

- Subagents no longer run the background observer (notes, reflections). They still compact, with the session model.
- Only reflections the reflector marks as lasting are saved to project memory; one with mostly the same words as a saved item refreshes that item. Each store keeps at most 500 unpinned items: past that, each new item replaces the least used one.
- A session in a temporary folder saves no reflections to project memory and gets no recall; reading memory never creates a database file.
- A `bash` call that sleeps 30 seconds or more is refused while one of the session's processes runs; the error points to process watches and `schedule`.
- Memory workers (observer, reflector, dropper, summaries) cache only their system prompt on Anthropic, instead of writing their one-off messages to the cache.
- The skills list in the prompt names each folder once; the `bash` description says each call starts in the working directory.
- Built-in model catalog refreshed from models.dev: 206 models added, 223 removed, prices and limits updated; the `llama` provider is gone from the source.

### Fixed

- A package installed both globally and in the project loads once (the project's copy), so its hooks and skills no longer run twice.

## [0.9.6] - 2026-11-15

### Added

- `--bare` for `-p`: one model call with no tools, no system prompt, no session, memory, skills, context files, MCP servers, hooks or reminders; prints only the answer text. Meant for editor completion. `--max-tokens N` caps the answer; `--stop TEXT` (repeatable) ends it at TEXT, sent as a stop sequence to Anthropic, OpenAI chat and Gemini and always cut client-side. See [automation](docs/automation.md#one-fast-model-call---bare).
- `--trace` records carry `ts` (Unix time in ms), and a `response` record marks when the response headers arrived.

## [0.9.5] - 2026-11-13

### Fixed

- Build: the workspace passes clippy 1.100 (`needless_range_loop` in a TUI test), and the ACP diff test passes on Windows. No change in behaviour.

## [0.9.4] - 2026-11-13

### Added

- Anthropic message threads on `api.anthropic.com`: after the first request of a session, only the new messages are sent (about 1 KB instead of the full conversation). Token use and prompt caching are unchanged. A rejected thread falls back to one full request.

### Changed

- Claude subscription requests no longer pose as Claude Code: novacode's own user agent, no `x-app`, no `claude-code-20250219` beta, no identity sentence. Only the required billing block stays. To bring the old headers back, see [Claude subscription headers](docs/providers.md#claude-subscription-headers).
- The output-token margin now grows with the input size instead of a fixed 4096 tokens.

### Fixed

- `edit`: in a file with mixed line endings, untouched lines keep their own ending.
- `find` and `grep`: a leading `./` in the pattern now matches.
- Markdown: HTML comments are hidden.
- Codex: the session header is `session-id` (was `session_id`).
- Streaming: a lone `\r` ends a line.
- MCP over HTTP: a reply over 16 MiB is refused instead of read into memory.

## [0.9.3] - 2026-11-10

### Added

- `novacode --acp`: run novacode inside Zed and other Agent Client Protocol editors (JetBrains, Neovim, Emacs). Chat with thinking, tool calls with reviewable diffs, permission cards, `ask_user` forms, pasted images and screenshots, model / thinking / mode pickers, slash commands, context use, and thread history. Each editor thread is a normal session you can `novacode attach` to. Setup is in [docs/editors.md](docs/editors.md).
- The session state (`hello.state`, `get_state`) now lists `modes` and the active `mode`.

### Fixed

- RPC and attach: a prompt that starts no run (`/mode`, `/goal status`, a mistyped `/command`) now answers `"disposition": "handled"` and no longer leaves the session marked busy.
- RPC: `set_model`, `set_thinking` and `/mode` answer after the change is applied and report an unknown model or mode as an error, instead of acknowledging first.

## [0.9.2] - 2026-11-10

### Fixed

- Windows: session files are saved under `~/.novacode/sessions/` again. The folder name kept `C:\`, which made it replace the sessions folder; sessions written before this fix are not listed for resume.
- Windows: repo notes find the repo's sessions, and paths outside the checkout (such as `/tmp/x`) no longer become notes.

## [0.9.1] - 2026-11-10

### Added

- Read delegation (`read.delegate`, on by default): `read` takes a `question` that the provider's small model answers with `file:line` references, and a full read of a text file over `read.delegateAboveLines` (400) lines returns the small model's map of its sections instead of the text. Ranged reads, scripts and providers without a small model read as before.
- Idle compaction (`memory.idleCompactTokens`, default 100000): when the prompt cache expired while you were away and the context is large, novacode compacts before the next run instead of rewriting the whole history into the cache.
- `models.small`: your own small model per provider, or `"*": "provider/model"` for one fixed model. Codex's built-in small model is `gpt-luna`.
- `agents.model`: the model for subagent types that name none (worker, reviewer, auditor), e.g. `small` or `sonnet`; unset keeps the parent's.

### Changed

- Super mode is compiled only with `--features super`; release builds ship without it (not ready for production).
- Old images stay in the conversation until it compacts; past 80 images the oldest 40 are cut at once. Before, every new image past 4 rewrote the whole prompt cache.

### Fixed

- TUI snapshot tests no longer depend on the version string's length.

## [0.9.0] - 2026-11-09

### Added

- Repo notes: novacode learns small facts about each repository from its earlier sessions (a failed tool call and the fix that followed: a command spelling that works, a missing tool, an environment variable, a moved path, a file whose edits keep missing). A note is used once 3 sessions show it and retired after 2 contradict it; the `memory.model` helper rewords them every 3 sessions. Notes live in `<repo>/.novacode/notes.md` (delete a line to drop one) and reach the model as the `repo_notes` prompt section in trusted folders. Turn off with `repoNotes.enabled: false`.
- Super fast mode: tasks and reviews run only fast checks of the changed code; the full suite and production build run once on merged main before deploy. `super.autoMerge` (default off) merges an approved task without a card; `task send` with `proof: true` keeps an approval.
- TUI: startup header on new sessions, the `?` shortcut sheet, click-to-cursor in the input, mouse and hints in overlays, and an activity line with elapsed time, turn tokens and the interrupt key.

### Changed

- Super: a merge whose base did not move re-runs no checks; a merge train runs fast checks once; a landed and finished task refuses new work (spawn a new task); no progress nudge while a tool call runs; an over-long `say` section is shown with a warning instead of refused.
- TUI: the view keeps its top line when content above changes height, markdown streams without reflow, tool rows keep fixed heights, scrolling and growing cards ease over about 60 ms (off in slow mode), panel rows sit in fixed columns with an accent rail for the selection, and icons are plain by default.
- LSP extension: servers start in the background, one deadline covers a whole call, and a server that dies fails its waiting requests at once.
- `scripts/build-musl.sh` honours `CARGO_TARGET_DIR`.

### Fixed

- The `tui-style.md` docs page ships with the binary.

## [0.8.11] - 2026-11-09

### Changed

- Super task sessions are named as super shows them (`T21-cefr-scoring-engine`, without the super-session stamp), fixed against `/name`, so attach windows publish that name as `@agent_name` for tmux side panels.

### Fixed

- A window attached to a session that reloads (super restarting on an upgraded binary) no longer exits with "Connection refused": it keeps retrying for up to 30 s until the session listens again.

## [0.8.10] - 2026-11-09

### Added

- **Session cleanup**: `sessions.cleanupDays` (default 14, 0 = off). Once a day at start, subagent and super review sessions older than that are deleted; user, super, task and live sessions are kept.
- **Close summary**: before super closes a write task, the task writes what was implemented, how the project changes, features added or removed and the release or deploy impact; super shows it and saves it under `summaries/`.

### Changed

- Images are at most 1568 px on the long side; opaque screenshots use JPEG when it is under half the PNG size. Only the newest 4 images are sent to the model; older ones become a short note.
- Super review briefs carry `git diff --stat` and the commands for the full diff, capped at 40 KB; review verdicts may be 2000 characters; length limits are stated in the `report` and `say` schemas.

### Fixed

- Compaction no longer repeats after every turn when it cannot bring the context under the threshold.
- A checkpoint writes its skipped-files list only when it changes.

## [0.8.9] - 2026-11-08

### Fixed

- **Super's board no longer rewrites itself in full many times a minute** (one host saw 86 GB written in 21 hours). Token counts and health times are saved at most once a minute with other changes; review briefs over 2000 characters live in their own files; done facts keep at most 200 changed paths; archived rows keep only their label, state, short request and summary; board.json is compact JSON. Old boards load as before and shrink on their first save.

## [0.8.8] - 2026-11-08

### Changed

- **Super asks only for gated steps**: merge, push or deploy; production data or schema; deleting; money or legal; scope changes; or a request with no sensible default. Everything else it decides, acts on, and lists under "Decided for you" in its update.
- The criteria card before a task starts stays only for tasks touching production data, schema or deploy; other tasks start at once with their criteria in the start update.
- A task blocked by a provider's quota moves to the same tier on another logged-in provider with room, instead of asking.

### Fixed

- Answers to General questions are kept on a General charter in super's state, so super no longer asks them again.
- A question identical to an open one is refused.

## [0.8.7] - 2026-11-08

### Added

- **Super works in parallel**: task briefs use the project's changed-only check and keep the full suite for integration; `task merge {tasks: [...]}` runs a merge train (one full check for several ready tasks, then all merge); each task process gets a CPU share (`CARGO_BUILD_JOBS`, `MAKEFLAGS`, `VITEST_MAX_*`, `NOVACODE_CPU_SHARE`).
- **Task holds**: `task hold` / `task resume`. Super never asks about a task you paused; stall checks skip held tasks.

### Changed

- **Super's cards never block its run**: questions and confirm cards return at once and your answer arrives as a wake, so super keeps driving other tasks. One open card per task action.
- Super's message limit is 40 words per task section instead of 60 per message.
- No todo reminder and no `agent wait` in super; checkpoint temp files live under novacode's home instead of /tmp.

### Fixed

- The after-steps deploy limit also reads the task's request and criteria ("no push", "stop before push").

## [0.8.6] - 2026-11-08

### Fixed

- **Super's provider holds lift when the provider works again**: a task, a review or super itself completing a request on that provider lifts the hold; rate-limit holds last at most one hour; holds saved by older versions lift at start. Quota holds still wait for their reset time.
- **`novacode stop` and SIGTERM end a session waiting on a card**: open cards close unanswered and the session ends promptly. Aborting a run also closes an open `ask_user` card.

## [0.8.5] - 2026-11-07

### Added

- **Super restarts itself after an upgrade**: when the novacode binary changes, super waits until it is idle (no run, no scout) and resumes the same session on the new version. Tasks keep running.
- **Unanswered questions are re-asked** every 30 minutes (`super.watch.remindMinutes`) with a desktop notification, without waking super's model.
- **Quota switch card**: when a task or its review hits a provider quota, one card asks at once to move them to another logged-in provider (Switch / Wait). Repeated quota wakes stop.

### Changed

- **Super speaks plainly**: each task gets Done / Next / Needs you, at most 60 words per message; commit SHAs, process ids and PIDs only when you ask for details. Plain-text fallback is cut to fit, never dropped.

## [0.8.4] - 2026-11-07

### Added

- **Super drives tasks to done.** A task blocked, stopped, or ready but not merged for 15 minutes with no open question to you counts as stalled (`super.watch.stallMinutes`); super must act on it. Merge, deploy, scope changes and deletes still need your card.
- **Deploy card at ready**: when the project instructions describe a deploy, a ready task asks once: Merge and deploy / Merge only.
- **After-merge steps**: `task spawn` takes `after` steps (deploy, live checks). Reviews judge only the criteria; the steps run once the merge lands.
- **Finished tasks close themselves**: answered read tasks, and write tasks whose merge landed and whose after steps are done. `task spawn` takes `replaces` to close the task it replaces.
- **Task numbers start at T1 in each super session**; tasks from an earlier session show as `<sid4>·T16-slug`.
- **Ship without review**: `task accept` ships a committed write task after one card.
- Super loads its root folder's `AGENTS.md` (or `CLAUDE.md` when there is none) and runs package hooks such as caveman and ponytail, keeping only the newest copy of each hook message.

### Changed

- **Super's questions are short points**: each question field is at most 40 words, at most 5 blockers; super's `ask_user` question at most 40 words. Charter-change cards show only Added, Removed and Kept points.
- `task merge` with a pull request reuses an open PR that already holds the task's exact commit.

### Fixed

- A queued review re-picks super's current model when its provider is on hold.
- `task review` works on a task that reported `blocked` when it has commits; untracked files under `worktree.copy` folders no longer refuse `done`; the board follows a task's branch change.

## [0.8.3] - 2026-11-07

### Fixed

- **Super reviews use super’s current model and thinking level**, rather than another provider or a tier override. Model and thinking changes apply to subsequent reviews; existing workers and running reviews are unchanged. Reviews blocked during startup can be explicitly retried using the current configuration.
- **Super sessions keep the name `Super · <folder>`**, including resumed sessions. Automatic naming and `/name` cannot replace that fixed name; normal session naming is unchanged.

## [0.8.2] - 2026-11-06

### Changed

- **Super messages group content by task subtitle**, with unrelated information under General. Questions require structured context explaining the request, verified result, blockers, impact, why input is needed, recommendation and decision. Choices distinguish planning from execution. Previously saved messages remain readable.
- **Antigravity tiers:** quick uses Flash medium, standard uses Flash high, and deep uses Argon when available and allowed, otherwise Flash high. Explicit overrides still take precedence.

### Fixed

- **Long question choices remain readable** through the scrolling viewport. Number shortcuts cannot immediately submit a choice whose full text is not visible.

## [0.8.1] - 2026-11-06

### Added

- **`/kill`** in an attached window (a super window, a task pane, `novacode attach`) ends that session after a confirmation card. After `/kill` in super's window, tasks keep running and the next `novacode --super` starts a fresh super session with the board kept; after `novacode stop` it resumes the same session. `/quit` still only closes the window.
- **Super's worker models follow its provider.** Tier presets name model families (claude: haiku, sonnet, opus; codex: gpt-luna, gpt-sol, gpt-astra; antigravity: gemini-flash-lite, gemini-flash medium and high) and resolve to the newest model of each family the provider offers, you're logged in to and isn't denied. Reviews run one tier up on another provider when one is available. A new `task model` action switches one or all tasks to another provider, only when you ask, after one card listing the changes. `super.tiers.<provider>.<tier>` overrides a preset; the old flat `super.tiers.<tier>` still works. See [super mode](docs/super.md).

## [0.8.0] - 2026-11-06

### Added

- **Super speaks in framed blocks.** Every message from super is a typed block (update, question, warning, done, note, reply) with the time, what triggered it and a status line per task taken from the board. A question always opens its own card. A "new since you last looked" divider marks what arrived while you were away (needs `focus-events on` in tmux), and a **Needs you** list at the top of the Tasks tab keeps open questions and warnings, also across a restart. See [super mode](docs/super.md).
- **Super stays small for days.** Its context is rebuilt on every wake from a code-written state block (board, each task's charter of brief, criteria and your decisions, open requests) plus the newest 6k tokens of chat. New `task note` and `task scope` actions (a scope change needs your card), a `history_search` tool, and a check that nudges super when you made a decision it didn't record. Tasks ask you when super's message conflicts with their brief.
- **Health checks and progress.** While tasks run, super checks them every `super.watch.everyMinutes` (default 30) using code-recorded facts (event age, running tool, error streak, repeated calls, unanswered cards); a fine check is silent. Tasks report progress at milestones and get one nudge after `super.watch.progressMinutes` (default 20) without one.
- **`/watch`** in a super window opens its live tasks in a tmux grid, 6 panes per window (outside tmux it prints the command).
- **Attach windows publish to their own tmux pane and herdr** (`@agent_*` options, including the account), so a super window and task panes show model, account and usage in the sidebar.

### Changed

- **`~/.novacode` protects only its secrets:** logins (`auth.json`, `auth-*.json`, `mcp-auth.json`), `trust.json`, `settings.json`, `extensions/` and `packages/`. Other files there (`run/`, `super/`, sessions, logs) follow the normal rules. Stale claim files of dead sessions are removed automatically. See [security](docs/security.md).
- **Super loads no package hooks**, and its scouts get every tool.

### Fixed

- **Review tasks can write their scratch folder** under the default sandbox, so they can run tests and the red-then-green check.
- **Stopping a hung task** ends its process when it doesn't answer.
- **`novacode --super` right after `novacode stop`** waits for the old super to exit instead of attaching to it.
- **Question cards keep their line breaks.**

## [0.7.0] - 2026-11-05

### Added

- **Super mode (experimental).** `novacode --super` starts one background super agent for a folder. You give it tasks; it runs each as a separate background session (in its own git worktree when it changes code), tracks them on a board, relays their questions and approvals to you labelled by task, checks every `done` against recorded proof, has a stronger model review each code change, and merges or closes only on your confirmation. A **Tasks** tab in the side panel shows the board; Enter attaches to a task (in a new tmux window inside tmux). Tasks outlive the super agent, and a restart reconnects them. See [super mode](docs/super.md).
- **`models.deny`** setting: glob patterns of models that are never used (session model, `/model`, subagents, helpers, judges). Denied models leave the model list; past costs still count. See [configuration](docs/config.md).
- **`worktree.copy`** setting: untracked project files (by default `AGENTS.md`, `CLAUDE.md`, `.mcp.json`, `.codegraph/`, `.claude/`, `.novacode/`) are copied into new worktrees, so a gitignored `AGENTS.md` or a codegraph index isn't lost there. Codegraph daemon locks and sockets are never copied.
- **Wire protocol:** `abort` takes `drop_queued` (also drops queued follow-ups and steering), `agent_end` lists the prompts a run consumed, `set_goal` starts an already-approved goal, and bash/process tool details carry a structured `exit_code`.

### Fixed

- **A git repo nested inside another** gets its own worktrees and git commands instead of the outer repo's.
- **Child processes of hooks, MCP servers, plugins and extensions** no longer inherit a task's identity variables.
- **Removing a worktree** names the changed files correctly (the first file lost its first letter) and handles file names git quotes.

## [0.6.7] - 2026-11-03

### Fixed

- **Switching model mid-session no longer breaks the next request.** A tool result without its tool call (or a second result for one call) is left out, and notes that land between a call and its result are sent after the result. Before, Claude could reject every request with `unexpected tool_use_id found in tool_result blocks`.
- **Rewind checkpoints survive a bad path.** A file git can't add (deleted while the snapshot ran, or behind a symlink) is skipped and listed, instead of failing the whole checkpoint. If the session's folder itself was deleted, novacode says so once instead of on every prompt. See [sessions](docs/sessions.md).
- **Accounts known to be rate-limited are skipped when rotating.** With every account out, a request fails at once with the reset time instead of bouncing between accounts. See [providers](docs/providers.md).
- **A request too large for the provider (HTTP 413) compacts and retries**, like other too-long errors. Z.AI's usage cap (code `1308`) counts as used up instead of being retried.
- **Long silent thinking no longer times out:** a streamed reply may pause up to 300 s between chunks (was 120 s).
- **`apply_patch` keeps CRLF line endings, a BOM and a missing final newline**, and refuses files that are not UTF-8.
- **Live bash output** no longer shows `�` where a character was split across chunks.
- **Codemode `searchTools`** ranks the tool whose name matches above tools that only mention it.

### Changed

- **Collapsed tool lines are dim** (`▸ 13 tool calls · 1 failed`), so the answer text stands out. See [TUI](docs/tui.md).
- **MCP servers keep running** across `/new`, `/resume`, `/tree`, rewind and `/reload` while their config is unchanged.
- **The stale todo reminder stops after 3 notes** for a list the model hasn't changed. See [tools](docs/tools.md).

## [0.6.6] - 2026-10-31

### Fixed

- **Worktrees no longer load the main checkout's `AGENTS.md`/`CLAUDE.md` too.** Inside a git worktree nested in its main checkout (such as `repo/.worktrees/feat`), only the worktree's own copy loads. Before, both copies went into the system prompt, doubling it and mixing two versions of the rules. Folders above the repo still load. See [context](docs/context.md).
- **Subagent reports are written in plain, complete sentences.** The old "terse fragments" style spread into the parent's own messages in long sessions, until words ran together without spaces.

## [0.6.5] - 2026-10-29

### Added

- **`novacode restore`** lists sessions whose process died mid-run (crash, kill, power loss) by name, id, age and folder, and resumes the one you pick. A subagent shows the title its parent gave it. See [sessions](docs/sessions.md).

### Changed

- **Startup shows one line** for interrupted sessions (`2 sessions were cut off mid-run: novacode restore`) instead of one line per session.

## [0.6.4] - 2026-10-29

### Added

- **Sessions name themselves.** After the first reply, the observer's small model gives an interactive session a short name, and `/resume` shows it instead of the first prompt. After each compaction it renames the session if the work moved on. It is a separate request, so the session model's cache is untouched. `/name` pins your own name. Not for `-p`, `--rpc` or `memory.enabled: false`. See [sessions](docs/sessions.md).
- **The name is visible outside:** tmux pane option `@agent_name`, `name` in `get_state` and the run file, `novacode status --format '{name}'`, and a `session_named` event.

### Fixed

- **Todo lists no longer freeze** when the work changes track: an open list the model hasn't touched for 10 replies, or that was compacted away, is shown to it again with a request to update it. A resumed session keeps its list past a compaction.

## [0.6.3] - 2026-10-29

0.6.2 was tagged but never published (a release build failed); its changes ship in this release too.

### Added

- **`"raw": true` for RPC `prompt`** sends the text to the model as written: no `!cmd`, slash command, skill, template, extension input or `@image`. Use it for generated prompts. See [automation](docs/automation.md).
- **Model loops are stopped.** A reply whose text or thinking keeps repeating the same block is cancelled and asked for again.

### Changed

- **`maxTokens` is the room for the answer.** Reasoning models get 16384 more for thinking on top (every provider counts thinking against the cap), clamped to the model's limit. Before, thinking could use up the whole 16384 and cut long answers off.
- **A cut-off reply is continued, not restarted:** the nudge quotes where the reply stopped and asks for the next character on.
- **Print mode exits `3`** when the reply is still cut off after asking the model to continue (was `0`). The TUI shows an error in that case.
- **Every agent-level retry sends `retry_rollback`**, so clients drop the text the failed attempt streamed.
- **Output cap keeps 4096 tokens spare** below the room left in the context window.
- **Folded turns keep every message** and fold each run of tool calls and notes on its own line. Notes from schedules, subagents and cache misses fold too, also when they arrive after the turn ended.
- **An inlined skill shows as `/name` plus your text** in the transcript, prompt history, session list and `/tree`, not as the whole skill.

### Fixed

- **Windows:** saving a session failed with `Access is denied.` (since the fsync change in 0.6.2).

## [0.6.2] - 2026-10-29

### Added

- **Skills as `/name`.** Type `/release-notes` instead of `/skill:release-notes`; `/skill:name` still works. Built-in, mode and extension commands and templates of the same name win; such a skill is completed as `/skill:name`. See [skills](docs/skills.md#using-a-skill-yourself).
- **Interrupted sessions.** When novacode dies mid-run (crash, kill, power loss), the session is listed at the next start and in `novacode agents` with its `novacode -r <id>` command, for 7 days or until resumed. A resumed one says it was cut off.

### Changed

- **Folded turns keep every message.** A finished turn shows all of the agent's messages, not only the last; each run of tool calls and notes between them folds to its own line.
- **Session saves are fsynced**, so a power loss keeps every saved entry.
- **A tool call cut off by a crash** tells the model it may have partly run (was: `No result provided`).

## [0.6.1] - 2026-10-27

### Changed

- **Lenient by default.** New setting `permissions.security`: `lenient` (the new default) or `hardened` (how 0.6.0 behaved). At `lenient`, `auto` mode almost never asks: no command judge, and Shared commands and most config-file writes run, logged. Catastrophic commands, file writes into credentials, and your own rules still stop, and changes to novacode's `settings.json`, `extensions`, `packages` and `mcp.json` still ask. On Linux with bubblewrap, commands run in a credentials-only sandbox: everything is writable except credential folders, token files and `~/.novacode` (read-only, still readable). A `permissions` value that doesn't parse, or a settings file with a syntax error, now means `hardened`. To keep the old behaviour, set `"permissions": {"security": "hardened"}`. `novacode doctor` shows the level. See [security levels](docs/security.md#security-levels).
- **Hardened is less noisy.** The command judge sees your `ask_user` answers. An `a` on a judge card for `git push` to a named remote or `ssh` to a host also lets the same push or host past the judge for the rest of the session, and the card says so.

## [0.6.0] - 2026-10-27

### Added

- **Windows x86_64 (experimental).** A release `.zip` for `x86_64-pc-windows-msvc` and `scripts/install.ps1` (`irm …/install.ps1 | iex`). Commands run in Git Bash, which must be installed (Git for Windows; `NOVACODE_BASH` picks another `bash.exe`). There is no command sandbox on Windows: `sandbox.mode` `auto` warns once and runs commands unsandboxed, `on` refuses them; the approval policy still applies. Process trees are stopped with Job Objects, live sessions talk over named pipes, `novacode update` replaces the running `.exe`, and the clipboard paste reads Windows' clipboard. Tested in CI and by hand on Windows 11. See [install](docs/install.md#windows).
- **`NOVACODE_VERSION`** for `install.ps1` installs a given tag.

### Changed

- **The risk gate reads `\` inside `"…"` as bash does:** it is kept unless it escapes `$`, `` ` ``, `"`, `\` or a newline. Before, every backslash there was dropped, so `"C:\Users"` was read as `C:Users`.
- **On Windows, protected paths match whatever the spelling:** case, `/` or `\`, trailing dots and spaces, `name:stream`, `\\?\` and `\\.\` prefixes, admin shares (`\\host\C$`), Git Bash `/c/…`, drive-relative `C:…`, 8.3 short names and `$USERPROFILE`/`$APPDATA`-style variables. `rm.exe`, `RM` and `C:\…\rm.exe` count as `rm`; `cmd`, `powershell` and `pwsh` ask before running. Permission rules match without regard to case on Windows, and `\` in a rule is a folder separator there.
- **Release tags with a `-` (`v0.6.1-rc.1`) publish as pre-releases**, so `novacode update` and the install scripts never pick one up.

### Known issues

- On Windows, capturing `novacode --bg`'s output in PowerShell (`$id = novacode --bg …`) waits until the background session ends. Use `cmd /c 'novacode --bg "…" > id.txt'` (see [automation](docs/automation.md#background-sessions---bg)).

## [0.5.0] - 2026-10-26

### Added

- **`/websearch`** picks the web search engine tried first (`auto`, `antigravity`, `gemini`, `brave`, `searxng`); `/websearch <engine>` sets it directly. Saved as the setting `web.search`, read on every search. The other engines stay as fallbacks, and an answer from a fallback says which engine failed first.

### Changed

- **`/account` opens a picker** of the current provider's accounts, with the active one marked. The pick is saved per provider in `~/.novacode/selected.json`: new sessions start on it, and Antigravity web search and `/usage` use it instead of always `default`. Automatic rotation still moves on when an account runs out, without changing the saved pick.

### Fixed

- **Commands the host answers itself no longer leave a stuck prompt box.** `/account`, `/mode`, `/goal ...` and `/usage` left their own text shown as a pending prompt below the reply until the next turn ended.

## [0.4.0] - 2026-10-26

### Added

- **Usage per account.** Subscription usage is cached per login in `~/.novacode/cache/usage/<provider>-<account>.json`, fetched with that account's token, so two Claude accounts no longer share one set of numbers. `<provider>.json` is still written, for the account a session uses.
- **Which account a session is on.** The tmux pane option `@agent_account`, `account` in `novacode status --json`, the `{account}` field for `--format`, and `account` in the RPC state. They follow account rotation, not only the start.
- **`/account`** lists the provider's accounts; `/account <name>` switches to one from the next request. Rotation still moves on when that account runs out.

## [0.3.3] - 2026-10-26

### Fixed

- **Background processes stop when a headless session ends.** Commands started with the `process` tool in a `--rpc` or `--bg` session, which includes every subagent, kept running after the session closed. These sessions now stop them on exit, as the interactive window already did.

## [0.3.2] - 2026-10-26

### Fixed

- **Symlinked config files stay symlinks.** When novacode saved `settings.json` (for example after an "Always" approval), `mcp.json` (`novacode mcp add`/`remove`) or `packages.lock.json` (`novacode install`, `uninstall`, `packages update`), it replaced a symlink with a regular file, so a dotfiles repo deployed with GNU Stow silently stopped getting updates. novacode now writes through the link to its target; the `.bak` copy sits next to the target. A dangling link is still replaced, as before.

## [0.3.1] - 2026-10-26

### Fixed

- **novacode no longer gets suspended after an unsandboxed command.** A command such as `zsh -i` could take over the terminal, and novacode then stopped at the next key press (`zsh: suspended (tty input) novacode`). On Linux, unsandboxed `bash` commands and `process` starts now run in their own session (`setsid`), with no terminal, like sandboxed ones already did. A `/dev/tty` prompt (for example `sudo` asking for a password) now fails at once instead of hanging until the timeout.

## [0.3.0] - 2026-10-25

### Changed: new defaults you will notice

- **Commands run in a sandbox (Linux).** When bubblewrap (`bwrap`) is installed, `bash` commands and `process` starts run inside it (`sandbox.mode`, default `auto`). They can read your files but write only in the project, `/tmp` and tool download caches (pip, uv, npm, pnpm, yarn, bun, cargo, go, …). Credentials, token files, shell history, browser and mail profiles and the keyring are hidden, secret environment variables are removed, and Unix sockets (Docker, ssh-agent, D-Bus) and io_uring are blocked. A command that needs one of these runs with `unsandboxed: true`, which is checked more strictly. Without bubblewrap, and on macOS, commands run as before. `novacode doctor` shows the sandbox state. Settings: `sandbox.mode` (`auto`, `on`, `off`), `sandbox.allowWrite`, `sandbox.denyRead`.
- **Command judge in `auto` mode.** A small model checks risky commands (network access, inline code, computed command names, bulk deletes, paths outside the project, unsandboxed runs) and file writes outside the project against what you asked for. When it blocks one, you get an approval card; in `-p` runs the call is refused. If the judge can't be reached, the command runs and you see a notice. Pick its model with `permissions.judge`, or set it to `off`.
- **Project trust re-asks when project config changes.** Trust now records a fingerprint of the folder's config (`.novacode/` settings, extensions, skills, agents, packages and lock file, `.mcp.json` here and in parent folders, `.claude/` skills, agents and commands). When it changes, for example after a `git pull`, novacode lists what changed and asks again. Non-interactive runs ignore the changed config and print a note. Installing the project's own packages with `novacode packages install` doesn't trigger the question.
- **More file changes ask first.** The `write` and `edit` tools ask before they change novacode's `settings.json` (it holds the permission rules), your skills, extensions, agents, prompts and packages under `~/.novacode`, `~/.claude/skills`, and shell startup files such as `~/.zshrc`. They refuse credential files and protected paths, also through symlinks.
- **Update check.** At most once a day, interactive sessions check novacode's latest release and your packages' latest releases in the background, and every start shows a notice while an update is available. Nothing is installed. Turn it off with `updates.check: false`.

### Added

- **Visible compactions.** While the context is compacted, the activity line says `compacting context`. When it is done, a full-width divider (`━━ context compacted · 182k → 41k tokens · 37 notes ━━`) stays in the transcript and never folds away. A new status-line segment, `compactions`, shows `compacted ×N`. JSON and RPC clients get a `compacting` event and a `compactions` state field.
- **Codemode checks and feedback.**
  - Before a script runs, it is checked for unknown tools, MCP servers and argument names, undefined variables and Node or browser APIs. A failed check replies `Script not run:` with line numbers and the tool's declaration, and no call runs.
  - MCP calls check their arguments against the tool's schema before reaching the server.
  - Errors carry a `Hint:` line for common mistakes. Every result ends with a footer (`[3 calls · 1.2 s · stored: a, b]`), and a failed script lists the calls that already ran.
  - Images from nested calls reach the script and can be passed on with `image()`.
  - MCP `outputSchema` is kept and shown as the return type. Each server's tool signatures are cached (`~/.novacode/cache/mcp-tools/`) and listed in the next session's codemode description.
  - A refused call stops the script's tool use, including calls already running.
  - Time spent waiting on you no longer counts toward the 300 s limit. `structuredClone` exists. The store is capped at 8 MiB.
- **Prompt history across sessions.** Up and Ctrl+R also reach prompts from this folder's recent sessions (subagent sessions skipped, up to 500 prompts).
- **Ask forms use the full editor.** Free-text and note fields wrap, show a real cursor, and take paste and the editor keys. Shift+Backspace deletes to the left everywhere.
- **Eval task `codemode-traps`**, and `evals/run.sh` reports codemode runs and failures.

### Fixed

- **Risk gate.** Wrapper options and their values (`nice -n`, `timeout`, `xargs`, `env -S`, `stdbuf`, `ionice`, `sudo`, …) no longer hide the real command. `tee`, `sed -i`, `perl -i` and `awk` output count as writes. Inline code that names a credential folder asks first. Git global options and `git -c` settings that run programs are checked, and force-like pushes ask. `deny` and `ask` rules match nested commands (`sh -c`, `$(…)`, wrappers).
- **Secret masking** also catches lower-case names such as `api_key="…"`, and masked values aren't masked twice.
- **TUI.**
  - Typing a no-break or ideographic space no longer crashes the session.
  - Text wraps at word boundaries, and tabs count as 4 cells.
  - Paste can be undone, Ctrl+R reaches older matches, and parked drafts are kept.
  - The approval card ignores keys for 400 ms after it appears, and Enter never approves.
  - The `@` file list refreshes, and a UI-thread panic restores the terminal.
  - Esc or Ctrl+C puts queued follow-ups back in the editor (not in attached windows).
- **Providers.**
  - A 120 s first-response timeout. The agent loop retries 4 times (2, 4, 8, 16 s), also after an error mid-reply.
  - Google per-minute 429s are retried with the server's delay instead of being treated as a used-up quota.
  - A token refresh that fails on a network error stays on the same account; a refused refresh switches account.
  - Whitespace-only tool output is sent as `(no output)`, and broken `\u` escapes in tool arguments are repaired.
  - Memory notes cut off at the output limit count as errors instead of empty notes.
- **Subagents.** The stall watchdog counts tool progress and doesn't stop a subagent that is waiting on its own subagents or on your answer. Subagents stop when the parent ends, worktree names never repeat, and open approval cards close when a subagent stops.
- **Tools.**
  - `edit` and `write` follow symlinks and leave your own `.bak` files alone.
  - `read` refuses files over 64 MiB and hints at clipped lines.
  - `grep` skips binary files and honours `.gitignore` outside git.
  - MCP calls cancelled with Esc tell the server.
  - One extension error no longer disables the extension for the session.
- **Commands and goals.** A line like `/tmp is full` is sent as a prompt, not rejected as an unknown command. `goal.judge` set to a model now uses that model.
- **Docs.** Installed docs refresh when a page changes, not only when the version does. Two full reviews of every page against the code.
- **Packages.**
  - `packages update` never moves a package to an older release.
  - A damaged lock file is an error and is never rewritten.
  - Pre-release tags order below their release.
  - The update check falls back to tags when a GitHub repo has no release.
- **`novacode auth status`** exits with code 1 when only keyless local servers (`ollama`, `lmstudio`) are listed.
- **Print mode** notes on stderr when the reply was cut at the output token limit or had no text.

[0.6.5]: https://github.com/Novaturiente/novacode/compare/v0.6.4...v0.6.5
[0.6.4]: https://github.com/Novaturiente/novacode/compare/v0.6.3...v0.6.4
[0.6.3]: https://github.com/Novaturiente/novacode/compare/v0.6.1...v0.6.3
[0.6.2]: https://github.com/Novaturiente/novacode/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/Novaturiente/novacode/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/Novaturiente/novacode/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/Novaturiente/novacode/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/Novaturiente/novacode/compare/v0.3.3...v0.4.0
[0.3.3]: https://github.com/Novaturiente/novacode/compare/v0.3.2...v0.3.3
[0.3.2]: https://github.com/Novaturiente/novacode/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/Novaturiente/novacode/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/Novaturiente/novacode/compare/v0.2.6...v0.3.0
