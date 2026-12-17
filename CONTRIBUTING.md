# Contributing to Task Tracker

First off: **thank you!** 🎉 Whether it's your first open-source contribution or your thousandth, you're welcome here. Bug reports, docs fixes, new themes, features, and thoughtful questions all make this project better.

## 🧭 Ways to contribute

- 🐛 **Report a bug.** [Open a bug report](https://github.com/Parv17k/tasktracker/issues/new?template=bug_report.yml)
- 💡 **Suggest a feature.** [Open a feature request](https://github.com/Parv17k/tasktracker/issues/new?template=feature_request.yml)
- 📝 **Improve the docs.** Typos, clearer wording and examples all count
- 🎨 **Design a theme.** One of the most fun first contributions (see below)
- 🧑‍💻 **Write code.** Pick up an issue or something from the [ideas list](#-ideas-to-get-you-started)

## 🚀 Getting set up

You need:

- **Rust 1.100.1** (pinned in `rust-toolchain.toml`; the crate's manifest MSRV is 1.85) for the backend, tests and MCP server. SQLite is bundled, so there is no database install.
- **Node.js 22.13 or newer** for the Vite frontend and production build. The compiled `tasktracker` binary needs no Node runtime.

```bash
# 1. Fork the repo on GitHub, then:
git clone https://github.com/<your-username>/tasktracker.git
cd tasktracker
npm install                 # UI dependencies + first production build
cargo build --locked

# 2. Run in dev mode (Rust API on :1717 + hot-reloading UI on :5173)
npm run dev
# → open http://localhost:5173

# MCP server over stdio (no web server needed)
cargo run --locked -- mcp
# or: ./target/debug/tasktracker mcp
```

> 💡 **Tip:** to experiment without touching your real tasks, point the app at a throwaway database:
> `TASKTRACKER_DB=/tmp/tt-dev.db npm run dev`

## 🗺️ Project map

src/main.rs         ← `tasktracker serve` (HTTP) and `tasktracker mcp` (stdio) entry points
src/domain/         ← all data & business rules: projects, columns, tasks, calendar, claims, settings (start here)
src/db/             ← SQLite connection, migrations, transactions
src/http/           ← Axum REST routes, static app serving, SSE, assistant/voice, push endpoints
src/reminders.rs    ← deadline reminder engine + Web Push delivery (VAPID)
src/assistant.rs    ← AI chat: board snapshot, streaming proxy, voice (speech-to-text / text-to-speech)
src/mcp.rs, src/mcp/ ← MCP server for AI agents: reads directly, writes become approval requests by default, claims
shared/due.js       ← "Due tomorrow" / "Overdue 2d" labels, shared by UI
shared/tags.js      ← tag colours and add/remove helpers
shared/estimate.js  ← estimate sizes, parsing ("M", "2.5h", "1d") and money formatting
shared/repeat.js    ← repeating tasks: repeat names and the next one's dates (also mirrored in Rust)
shared/calendar.js  ← working hours, block repeats, free time, "does the work fit", and the plan suggester
web/public/
  sw.js             ← service worker: versioned precache, offline shell, push & notification clicks
  manifest.webmanifest, icons/
web/src/
  store.js          ← Zustand store with optimistic updates
  router.js, routes.js ← "/" home, "/p/:id" board, "/calendar", "/tasks/open[/:id]"
  api.js            ← fetch client, SSE subscription, offline snapshot fallback
  offline.js        ← opt-in read-only IndexedDB snapshots + offline state
  pwa.js, pwa/      ← SW registration & updates, install plan, push/reminder policy (pure helpers in pwa/)
  components/       ← Home, OpenTasks, TaskDetail (+ board TaskSheet adapter), Board, Timeline, Calendar, AgentInbox, Chat, Reminders, …
tests/              ← cargo integration tests (migrations, domain parity, REST matrix, SSE, MCP, reminders, open tasks)
test/characterization/ ← recorded legacy fixtures/golden data used by the Rust parity tests
```

**Golden rule:** business logic belongs in `src/domain/`, so the web UI and the MCP server always behave the same way. If you add a capability, consider exposing it in **both** the REST API and the MCP server. The browser's `shared/*.js` helpers must stay in sync with the Rust rules they mirror (dates, repeats, estimates).

## 🎨 Adding a theme (a great first PR)

1. In `web/src/styles.css`, copy an existing `[data-theme='…']` block and give it a new id. Every colour, font and shadow is a CSS variable.
2. Add an entry to `web/src/themes.js` with a name, tagline and four swatch colours.
3. If it's a dark theme, set `dark: true` on its entry in `themes.js` (for dark toasts and Mermaid diagrams), and add its id to the `--bar-l: 0.65` block in `styles.css` so the home-page status bars stay readable.
4. Check that text is readable (aim for WCAG AA contrast), and that due-date chips, priority icons, formatted notes (including a Mermaid diagram) and the home page's status bars all look good.
5. Include a screenshot in your PR!

## ✅ Before you open a pull request

- [ ] `npm test` (`cargo test --locked`) passes, and you've added tests for new data-layer behaviour; `cargo fmt --all -- --check` and `cargo clippy --locked --all-targets -- -D warnings` are clean
- [ ] `npm run build` succeeds (and for service-worker changes, offline launch and an update with an old tab open still work — the build injects the version into `sw.js` and `sw-precache.json`, never edit `web/dist` by hand)
- [ ] New domain/HTTP/MCP behaviour has matching coverage; keep `web/src/pwa/*` pure policies and Rust domain rules in sync where they share a contract
- [ ] You tried your change in the browser, ideally in a light theme **and** a dark one
- [ ] UI changes include a screenshot or short GIF
- [ ] The PR is focused on one thing (smaller PRs get merged faster)

### Code style

- Plain modern JavaScript (ES modules) and React function components
- Match the surrounding code: naming, comment density, Tailwind utility style
- Keep the UI **calm**: fewer buttons, sensible defaults, autosave over confirm dialogs
- Use theme variables (`bg-card`, `text-muted`, `border-line`, …), never hard-coded colours

### Commit messages

Short and descriptive, in the imperative mood:

```
Add Catppuccin theme
Fix overdue count ignoring tasks with a due time
```

## 💡 Ideas to get you started

The [roadmap in the README](README.md#-roadmap) has the bigger picture. These are good places to start:

| Idea | Difficulty |
| --- | --- |
| More themes, including light twins of dark ones (Rosé Pine Dawn, Tokyo Night Day, One Dark, Ayu…) | 🟢 Easy |
| Keyboard shortcuts help dialog (<kbd>?</kbd>) | 🟢 Easy |
| Clickable `#id` task links in chat replies | 🟢 Easy |
| Copy button on chat replies | 🟢 Easy |
| Repeat in quick add: `Water plants *weekly` (parser in `web/src/dates.js`, names in `shared/repeat.js`) | 🟢 Easy |
| More home-page sorts: next deadline, most overdue, recently updated | 🟢 Easy |
| Timeline: a "jump to today" button and remembering scroll position | 🟢 Easy |
| Saved filters (a tag + deadline + search combination) | 🟡 Medium |
| Custom repeats: "every 3 days", "every Mon and Thu", "last Friday of the month" | 🟡 Medium |
| End a repeat after N times or on a date | 🟡 Medium |
| Move several tasks to another project at once (multi-select on the board) | 🟡 Medium |
| Timeline: show project start/end milestones you set by hand | 🟡 Medium |
| Calendar: import an `.ics` file, or subscribe to a calendar feed as busy time | 🟡 Medium |
| Calendar: start the timer when booked task time begins | 🟢 Easy |
| Snooze a reminder from the notification | 🟡 Medium |
| Export / import the board as JSON or Markdown | 🟡 Medium |
| Command palette (<kbd>⌘K</kbd>) | 🟡 Medium |
| Natural-language task capture: "renew insurance next Friday, high priority" → a filled-in task | 🟡 Medium |
| Daily briefing notification: what's due and a suggested plan | 🟡 Medium |
| Undo button on applied chat changes | 🟡 Medium |
| Native tool calling for providers that support it (keep the approval card) | 🟠 Advanced |
| Planning agent: propose deadline, priority and breakdown changes as a diff you approve | 🟠 Advanced |
| Semantic search with local embeddings | 🟠 Advanced |
| Streamable-HTTP transport for the MCP server | 🟠 Advanced |
-
**Working on AI features?** Business logic still belongs in `src/domain/`; the chat (`src/assistant.rs`) and MCP server (`src/mcp/`) should call it, never write SQL themselves. Test against a local model (Ollama or LM Studio) so you don't need an API key, and never commit keys or provider URLs.

Want to take one? Comment on (or open) an issue so nobody duplicates work, and feel free to ask questions there.

## 🙋 Need help?

Stuck? Unsure if an idea fits? [Open an issue](https://github.com/Parv17k/tasktracker/issues/new/choose). There are no silly questions. We'd rather help you finish a PR than have you give up on it.

## 🤗 Be kind

Be patient, assume good intent, and help newcomers along.

---

Thanks again for helping make Task Tracker better. 💚
