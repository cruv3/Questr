# Architecture (draft)

```
┌───────────────────── Docker container ─────────────────────┐
│                                                            │
│  Web app (React)  ◄──HTTP/WebSocket──►  Backend (Rust)     │
│  incl. live browser view                axum, SQLite       │
│                                          │          │      │
│                              spawns +    │          │ CDP  │
│                              streams     ▼          │      │
│                                  Codex CLI (agent)  │      │
│                                          │          │      │
│              ┌───────────────────────────┼─────┐    │      │
│              ▼                           ▼     ▼    ▼      │
│         Web search            Mailbox         Chrome (MCP) │
│                               (IMAP/SMTP,     headless,    │
│                                by Questr)     one shared   │
│                                               instance     │
└────────────────────────────────────────────────────────────┘
   volume: /data  (database, Codex login, browser profile)
```

## Components

- **Backend (Rust):** REST and WebSocket API. Stores jobs, applications and
  the user's profile in SQLite. It also schedules agent runs and streams their
  progress to the UI. It splits each job into steps and runs them as
  separate Codex runs (see "Agent runs" below). It connects to Chrome over
  CDP to power the live browser view.
- **Web app:** dashboard for jobs, scores, drafts and approvals, plus a live
  view of the agent's browser.
- **Agent:** the Codex CLI, driven by the backend through `codex app-server`
  (see "Driving Codex" below), configured from `agent/`.
  - `agent/skills/`: task instructions such as "search jobs", "score a job",
    "write an application" and "fill in a form".
  - `agent/mcp/`: MCP server config for Chrome automation, Questr's own MCP
    server and others.
- **Chrome:** one headless Chrome inside the container with a persistent
  profile in `/data/browser-profile`. The agent and the user share it.

## Decisions

### Logging in to job sites: a live browser view in the web UI

There is no virtual display (no Xvfb, no VNC). Instead:

- Chrome runs headless (`--headless=new`) with a persistent profile. Its
  DevTools port (9222) listens only inside the container. It gives full
  access to every logged-in session and is never exposed.
- The backend talks to Chrome over the Chrome DevTools Protocol (CDP):
  - `Target.getTargets` and related events give the list of tabs.
  - `Page.startScreencast` streams frames of the active tab.
  - `Input.dispatchMouseEvent` and `Input.dispatchKeyEvent` forward the
    user's clicks and key presses.
  - `Page.javascriptDialogOpening` and `Page.fileChooserOpened` cover
    dialogs that the screencast does not show.
- The web app draws JPEG frames on a canvas, keeping only the newest
  waiting frame during decoding. Frames and input commands carry the
  target ID so the viewer can discard outdated frames and the backend
  can reject input for another tab. Zoom changes only the local canvas.
- The agent's Chrome MCP connects to this same instance (Playwright MCP
  `--cdp-endpoint` or Chrome DevTools MCP `--browser-url`). It does not
  start its own browser. Because the profile is shared, a login the user
  makes also works for the agent while that session is valid.

Hand-over flow:

1. The agent needs a manual login, captcha or 2FA code. It pauses and the
   UI shows "Please log in here". (A plain "verify you are human" checkbox,
   such as Cloudflare Turnstile, gets one click. A persistent check,
   picture, digit challenge or puzzle goes to the user. No solving
   services or hiding automation.)
2. The user opens the browser and finishes the step in the embedded tab.
3. After the user confirms, the agent checks for an existing submission
   before continuing.

Only application steps enable Playwright MCP vision and image responses.
Their read-only `inspect_form` tool requires a single tab of the active
turn matching the exact HTTPS URL. It checks the main document in an
isolated world and reports field positions, validation categories, busy
indicators and verification hints. It omits field values and page text.
When the accessibility snapshot misses a control or the submit button
stays disabled, the agent checks validation and uploads, then inspects
the current viewport. A disabled button alone does not identify a captcha.
The agent avoids screenshots of login and security code screens and
never uses coordinates to submit an application.

Before handing off a login, the active browser turn may call `sign_in`
on a portal's existing-user form. This tool is available during browser
search, browser-based scoring and application steps. The turn token and
the set of tabs open before the turn are checked. The agent supplies
the HTTPS origin and any company parameter. A single matching new tab
must exist. Tabs opened through the UI or by background readers are excluded. Manual
sign-in uses the selected tab and saved login ID instead. Neither path
creates an account or returns credentials through the tool or API.

`site_logins` stores a sealed username/password pair and a separate
automatic-use flag. The authenticated context includes the exact HTTPS
origin and optional company identifier. SuccessFactors requires an
explicit company. Mail passwords keep their existing empty context and
key format. Automatic reservations are atomic with a 30-minute cooldown.
The backend attaches to the main frame via CDP, rechecks its origin
and runs a fixed function in an isolated world. Only an unambiguous
same-origin POST login may be submitted. The script clears the password
field after the click. Agents check the resulting page and hand off
verification and unsupported forms. The portal itself and processes
inside the container are trusted. Browser scripts can see their form
inputs, and the agent shares the container and browser with Questr.

### Browser tabs

- Every step closes the tabs it opened when it ends, whether it succeeded,
  failed or was cancelled. The backend checks this and closes any tab a
  finished step left behind.
- A tab may stay open only while its step is waiting for the user (for
  example for a login). The UI lists these waiting tabs.
- A waiting tab holds its browser slot. It closes only when **both** are
  true: it has waited longer than a minimum time (setting, default 30
  minutes), **and** another step is queued for a browser slot. If nobody else
  needs the slot, the tab stays open and nothing is lost. The step then shows
  as "needs you".
- When no step needs Chrome, Chrome stops.

#### Not losing work when a tab closes

1. **Log in first.** A browser step checks first whether the site needs a
   login, and tries a saved login or asks before filling in anything. Often this cannot be
   seen in advance, and a site asks for a login in the middle of the
   application. For that case:
   - **Checkpoint before every hand-over.** Before the agent asks the user
     for anything, it saves a checkpoint. The backend enforces this: a
     hand-over request without a fresh checkpoint is refused.
   - **Log in in a second tab.** If the form can stay where it is, the user
     logs in in a new tab of the same profile, and the form tab is left
     alone. The session then applies to the form tab too, often after a
     reload. If the site forces the login in the same tab, the checkpoint
     covers it.
   - **Learn per site.** Questr keeps short notes per site, for example
     "asks for a login when you click Apply" or "keeps application drafts".
     The agent reads them before it starts and writes new findings after it
     finishes. The next time, it checks for a login at the start.
2. **Checkpoints.** While it fills in a form, the agent saves its progress
   through Questr's MCP server (`save_progress`) after each form page: the
   URL, the page of the form, each field with the value it entered, and the
   uploaded files. The answers themselves are already in the database
   (profile, saved answers, documents).
3. **Agent memory.** The Codex session id is stored with the step. On resume
   the backend continues the same thread (`thread/resume`), so the
   agent still knows what it did and why.
4. **Resume.** A new tab opens at the saved URL. Many sites keep a draft of
   the application in the user's account; then the agent only checks it and
   continues. Otherwise it fills in the form again from the checkpoint. That
   is quick and cheap, because every value is already decided. It only
   compares the form with the saved fields, in case the site changed.

Known risk: some sites detect headless Chrome and block it. If an important
site does, we can add an option to run the same Chrome headful under Xvfb.
The live view stays the same because it uses CDP in both cases.

### Applying: how it works today

Code: `backend/src/browser/` (Chrome, CDP, live view) and
`backend/src/apply.rs` (the apply step's tools and requests). Skill:
`agent/skills/fill-application-form`.

- **Chrome** starts on first use (a browser step or an open live view)
  with the flags above, a desktop user agent (headless Chrome says
  "HeadlessChrome", which some sites block) and
  `--disable-blink-features=AutomationControlled`. Stale profile locks are
  removed first: a new container has a new host name. Chrome stops after 5
  minutes without a step or a viewer, and starts again when it died.
- **Live view:** `GET /api/browser/live` (WebSocket) as described above;
  `GET /api/browser` lists the tabs, `POST /api/browser/tabs` opens one.
- **Starting:** `POST /api/jobs/{id}/apply` with mode `submit` or
  `fill_only` creates a run with an `apply` step (plus cover letter and CV
  if the job has none; `apply` needs both). The click in the UI is the
  approval. With the approval setting "Never", the mode is always
  `fill_only`. A job marked applied cannot be started.
- **One form at a time:** apply steps share one slot, whatever the browser
  slot setting says. All steps share the profile and its logins, and two
  agents in one account at once confuse sites.
- **The step's tools:** Playwright MCP, started by Codex per step in the
  step's folder (`--cdp-endpoint` to the shared Chrome, `--ignore-roots`, so
  it reads upload files only from that folder), and Questr's
  `get_application` (mode, job, CV and cover letter written to the step's
  folder as `Lebenslauf_<Name>.pdf` and so on, the user's extra documents
  (references, certificates, transcripts from the `extra_documents` table,
  named after their labels, cut to 32 characters, with the smaller copy
  next to any file over 2 MB once the user approved it), the letter as text, saved
  answers, site notes, checkpoint, earlier attempts), `get_site_notes`,
  `add_site_note`, `save_progress`, `ask_user` and `report_result`.
- **Waiting for the user:** `ask_user` blocks until the user answers in the
  web UI (Needs you, Browser) or the "waiting tab" time runs out. The turn
  and its tab stay as they are, which is simpler than resuming the thread
  later. Questr's MCP server gets a longer tool timeout for these steps, and
  the step's time limit is 40 minutes plus twice the waiting time. A login
  or captcha request needs a checkpoint from the last 10 minutes, unless
  nothing was filled in yet. Open requests expire on restart.
- **Result:** `report_result` once per step: `submitted`,
  `maybe_submitted` (no clear confirmation; never retried), `filled` or
  `not_possible`. A sent application marks the job applied. In fill-only
  mode `submitted` is accepted only after a `check` request the user
  answered. The step is done only with a result.
- **Tabs:** tabs that appeared during the step are closed when it ends.

### Email: the user's own mailbox over IMAP and SMTP

Questr reads and sends mail itself (`backend/src/mail/`), so any normal
mailbox works: Gmail, GMX, Web.de, Posteo, a web host's mailbox, a
company's server. Microsoft mailboxes (Outlook.com, Hotmail,
Microsoft 365) do not: Microsoft allows only OAuth, which would need an
app registration per installation. Addresses that are only forwarded
(Cloudflare Email Routing, a registrar's forwarding) have no mailbox and
cannot be connected either.

- **Connecting** (`mail/discover.rs`, Email card on the Sources page): the
  user gives the address; Questr finds the servers like a mail program
  does: Thunderbird's provider list (ISPDB), the domain's autoconfig file,
  the provider behind the domain's MX records (looked up in the ISPDB),
  and at last the usual host names (`imap.`, `smtp.`, `mail.`). It knows
  which providers need an app password (Google, Apple, Yahoo) or IMAP
  turned on (GMX, Web.de), and says so. Connecting logs in to IMAP and
  SMTP (without sending anything) and finds the sent and drafts folders by
  their special-use marks or usual names. Reading and sending may use
  different logins.
- **The password** is stored encrypted (ChaCha20-Poly1305) in the
  `settings` table. The key is `QUESTR_SECRET_KEY` (64 hex characters) or
  `/data/secret.key`, made on the first start. The web app gets the
  mailbox without passwords; the agent never sees them.
- **Agent tools** (`mail/tools.rs`): `mail_search` (inbox, sent, drafts or
  a user-configured mailbox folder; since, from,
  to, subject, text), `mail_read`, `mail_draft` (saved in the drafts
  folder) and `mail_send`. A mail's id is its folder and IMAP UID
  (`inbox/123`). The agent gives text and signature lines; Questr builds
  the mail (plain text and simple HTML, the profile's name as sender, its
  own Message-ID, In-Reply-To and References for replies). Nothing deletes,
  moves or flags mail.
- **Per-turn access:** Questr's MCP server lists and accepts the mail
  tools only as far as the caller may use them, checked on every call:
  the inbox check reads, and drafts when mail drafts are automatic; the
  Assistant reads and drafts; an approved apply step ("Apply with Questr")
  may send, in fill-only mode it drafts. Nothing else gets mail. Codex's
  own apps and plugins are off.
- **Sending:** at most one mail per apply step (`mail_log`), attachments
  only from the step's own folder (the CV and cover letter PDFs). A copy
  goes to the sent folder, except where the server keeps one itself
  (Gmail).
- **Threads:** a conversation is known by the Message-ID of its first
  mail (the first `References` entry). The thread of an application sent
  by email is stored with it (`applications.email_thread_id`), so the
  inbox check matches the reply.
- **Inbox check:** a `mail` task (skill `check-mail`) every hour by default
  (`settings.mail.intervalMinutes`, 0 = only when asked), only while a
  mailbox is connected and mail is on. It reads the mail since the last
  good check (the first one looks back 30 days) and saves what belongs to
  the job search in `emails` with its job. It checks `INBOX` and every
  additional exact IMAP folder name the user configured in chat. Each
  watched folder gets its own initial 30-day backfill and scan cursor.
  Folder access is restricted to the configured names.
  Questr reads sender, subject,
  date and ids from the server, not from the agent. `save_emails` skips
  mail it saved before. A rejection, an interview invitation or an offer
  sets `jobs.response` (the newest such mail wins); any answer from an
  employer marks the job applied. Mail that needs an answer, interviews,
  questions and offers are open on Needs you until the user marks them
  done or a later check sees the user's reply. With the job alert source
  on, the same check reports the jobs in alert mails (see Job search).
- **Reading in Questr:** Needs you and the job page show a saved mail's
  full text, fetched from the mailbox by its Message-ID from the inbox,
  sent folder, legacy Gmail label or watched folders. For Gmail mailboxes
  there is also a link to the mail in Gmail.
- **Sender address:** mail goes out from the connected mailbox. When the
  profile's email is another address, Questr looks in the inbox for mail
  to it (on connecting and after each good check). Found: the address is
  forwarded to this mailbox, replies to both are read, and apply steps keep
  the profile's email in the signature. Not found: the Email card and the
  Assistant (once per chat) say so: connect that address's mailbox
  instead, or put the mailbox's address in the profile.

- Codex logs in inside the container with a device code
  (`codex login --device-auth`). The web UI can walk the user through this on
  first start.
- The Codex login state lives in the `/data` volume so it survives restarts.

### Driving Codex: `codex app-server`

The backend does not call `codex exec`. It starts `codex app-server` and
talks JSON-RPC with it over stdin and stdout. The parts Questr uses:

- `thread/start`, `turn/start`: start a step.
- Live events (`item/started`, `item/completed`, `turn/completed`): every
  message, command and tool call as it happens. They feed the worker
  terminal and the "Now" line in the UI.
- `turn/steer`: send a message into a turn that is still running. The agent
  takes it into account right away. This is **steering** in the UI.
- `turn/interrupt`: stop a turn.
- `thread/resume`: continue a thread later, for example after a checkpoint
  or for the next chat message.

How Questr uses it:

- **One app-server process** serves every step. It starts on first use and
  again if it exits. Each step is its own thread; the backend routes events
  by `threadId`.
- **Instructions:** the backend reads `agent/instructions.md` (shared rules)
  and the step's `agent/skills/<name>/SKILL.md`, and passes both as
  `developerInstructions` in `thread/start`. Passing a skill as a `skill`
  input item does not load it: in a test the agent first had to search the
  disk for the file.
- **Per-step config:** `thread/start` takes config overrides. The backend
  sets the step's own Questr MCP URL there (see below) and turns off apps
  and plugins for text-only steps.
- **Model selection:** `agent::TurnModel` sets `gpt-6-luna` with high
  reasoning effort for web and browser searches, source discovery, triage
  and scoring. CV and cover letter steps use `gpt-6.1-terra`, including
  short answers, revisions and the independent reviewer that inherits the
  writer's model. Other work keeps the Codex default. Each step or task
  logs the model returned by `thread/start`. No shared config is changed.
- **Events:** `item/started` gives the "Now" line, `item/completed` the log
  entry, `item/agentMessage/delta` the text as it is typed,
  `thread/tokenUsage/updated` the token use, `turn/completed` the end.
- Codex runs with `approval_policy = "never"`; any request it still sends
  is declined.

The app-server is marked experimental by Codex. We pin the Codex version in
the image and update it on purpose, with a test run.

Codex's own apps and plugins are turned off. Otherwise the apps of the
ChatGPT account (for example Canva) start too and fail with auth errors.
Mail goes through Questr's own tools.

**Signing in from the web UI.** Nobody needs a terminal to sign Codex in.
`POST /api/codex/login` runs `codex login --device-auth` with Questr's
`CODEX_HOME`, reads the link and the one-time code from its output and
returns them; the Setup page shows them and polls `GET /api/codex/login`
until the process ends. `POST /api/codex/api-key` runs
`codex login --with-api-key` with the key on stdin. After either sign-in
the backend drops its app-server handle, so the next turn starts a new
app-server that reads the new `auth.json` (turns that still run keep the
old one until they end). Whether Codex is signed in is still read from the
presence of `auth.json`.

### Agent runs: a pipeline per job, run by the backend

The backend, not Codex, splits the work for one job into steps and runs each
step as its own short Codex run. A step that waits for others is not a
running process, so it uses no memory while it waits.

```
score job ──► ┌─ letter or short answer, if requested ─► review ─┐ ──► apply
              └─ tailor CV ────────────────────────────► review ─┘
                                  (run in parallel)
```

- A **worker** handles one job from start to end. Several workers run in
  parallel.
- Parallel writing steps have no Chrome MCP. Their reviewers receive
  images of the rendered PDF pages from the backend.
- Only steps that need a browser take a **browser slot**. When all slots are
  busy, the step waits in a queue.
- The backend sees every step, so the UI can show progress per step, and a
  failed step can be retried alone.
- Each step has its own skill in `agent/skills/`, for example
  `score-job`, `write-cover-letter`, `write-short-answer`, `tailor-cv`,
  `review-document` and `fill-application-form`.
- A step counts as done only if it saved its result through the MCP server
  (a score, a document). An agent that just ends with a message fails the
  step, with its last message in the log. Each attempt starts with
  `steps.result_saved` cleared. Score and document saves set it in the
  same transaction as the result, scoped to the running attempt.
- `save_score` stores ordered requirement matches alongside pros and cons
  in `jobs.score_details`. The backend checks that each excerpt occurs
  in the saved posting or master CV, allowing whitespace differences.
  The model judges relevance and scope. The server rejects explicit
  evidence gaps labeled as direct matches. A required conflict caps the
  score at 39. An unverified required match or a set of core tasks with
  no direct match caps it at 84. A fingerprint of the posting,
  master CV and preferences hides outdated matches and flags the score
  on the job page. Older scores remain readable without matches.
- Both writers use these matches through `get_job`. They fall back to
  the current posting and profile when no matches are available.
  `previousDraft` contains the current private draft or, on the initial
  turn, the latest saved version for the requested kind and job.
  The current profile remains the source of facts.
- State lives in SQLite. After a restart, interrupted runs go back into the
  queue; finished steps are kept. A failed or stopped run can be retried,
  and only its unfinished steps run again.
- A step that runs longer than 20 minutes is stopped.

### Settings live in the web UI

Everything the user may want to change is set in the web UI and stored in
SQLite: worker count, browser slots, schedules, profile, and so on. Changes
apply to the next run, with no restart.

Only what is needed before the web UI can start stays in environment
variables: the port and the data directory.

### Resource usage and default settings

Defaults must fit most servers without any tuning. The backend reads the
container's memory limit (`/sys/fs/cgroup/memory.max`, or the host's total
memory if there is no limit) and picks the defaults from it:

| Memory     | Workers | Parallel steps per job | Browser slots |
|------------|---------|------------------------|---------------|
| under 2 GB | 1       | 2                      | 1             |
| 2–4 GB     | 3       | 2                      | 1             |
| 4–8 GB     | 4       | 2                      | 2             |
| over 8 GB  | 6       | 2                      | 3             |

These numbers are first guesses and must be measured with `docker stats`.
The settings page shows the detected memory and the recommended values, and
it has a "reset to recommended" button.

Rough memory per part (estimates, not measured yet):

| Part                                | Memory               |
|-------------------------------------|----------------------|
| Backend and SQLite                  | 20–50 MB             |
| One Codex run without browser       | 50–100 MB            |
| One browser slot (Chrome tab + MCP) | 300–800 MB           |
| Chrome base processes               | 150–250 MB           |

Ways to keep memory low:

- Chrome starts only when a browser step or the live view needs it, and it
  stops when it is idle.
- Chrome flags: `--disable-dev-shm-usage` (Docker's default `/dev/shm` is too
  small, and a large `shm_size` counts against the memory limit),
  `--renderer-process-limit=2`, `--disable-gpu`, `--disable-extensions`.
- Tabs close after each step (see "Browser tabs").
- The live view streams at a low frame rate and only while it is open.
- docker-compose sets `mem_limit` and an equal `memswap_limit`, so the
  container cannot push the server into swap.
- If the kernel kills a process at the limit (most likely a Chrome tab), the
  backend notices, restarts Chrome if needed and marks the step for retry.

More parallel runs also use OpenAI tokens faster and hit rate limits sooner.

Possible later option: a "local browser" mode, where a Questr browser
extension lets the agent drive the user's own Chrome instead of Chrome on the
server.

### Questr's own MCP server

The backend offers its own MCP server to the agent. Agents read and change
Questr's data only through it. They do not write files that the backend
then has to parse.

- It runs on the backend's port at `/mcp/{token}` (Streamable HTTP, JSON
  responses only). Each step gets a new random token, so every tool call
  belongs to exactly one step and job. The token stops working when the
  step ends.
- Each step sees only the tools it needs. For example: `get_profile` and
  `get_job` for all; `save_job_details` and `save_score` for scoring;
  `save_cover_letter` or `save_cv` for the documents. Source tasks have
  their own (see "Job search").
- Tool input schemas come from the Rust types (`schemars`), with all
  sub-schemas inlined.

Planned tools:

- `get_profile`, `update_profile`
- `get_preferences`, `update_preferences`, `add_rule` (for example "no jobs
  in temporary employment agencies")
- `list_jobs`, `get_job`, `set_job_status`, `save_score`
- `save_document` (cover letter, CV), `ask_user` (a question for the user)
- `save_progress`, `get_progress` (checkpoints while filling in a form)
- `get_site_notes`, `add_site_note` (what the agent learned about a site)

Every change made through these tools is logged with its old value, so the
user can see and undo it.

### Web UI access: no login

The web UI has no password and no setup code. Questr is a single-user tool,
and access is limited by the network instead: `compose.yaml` publishes the
port on `127.0.0.1` only. Users who want to reach it from other devices put
it behind a private network such as a VPN. Because the UI controls a browser
with the user's logged-in sessions, it must never be exposed to the internet.

### Setup wizard

On first start the web UI runs a setup wizard. Each step can be done again
later from the settings.

1. **Codex login:** device code flow, with the code shown in the UI.
2. **Gmail:** check that the Codex Gmail plugin works.
3. **Profile:** upload a CV. An agent reads it and fills in the profile
   (experience, skills, languages, contact data). The user checks and fixes
   it.
4. **Job preferences:** roles, places, remote or on-site, salary, and
   exclusions.
5. **Job sites:** pick the sites to search, and log in to them through the
   live browser view.
6. **Approval mode:** what needs the user's OK before it happens. The default
   is that nothing is submitted or sent without approval.
8. **Resources:** show the detected memory and the recommended worker
   settings, and let the user change them.

### Ideas: a coach that reviews the profile

An `ideas` task (skill `review-profile`) runs like the other source tasks
in the scanner. It reads the profile, the search plan, signals (ratings
with reasons, applied and dismissed jobs, the best and worst scores) and
earlier ideas, and saves a review with `save_review`: a summary, a grade
per area, and at most eight new ideas (twelve open at most).

- An idea may carry one action: an edit of a profile field (`find` must
  occur exactly once, so the change is exact) or search terms to add,
  with terms to take out (`remove`) when the plan's six are full.
  Questr checks it when the agent saves it and again on Apply, and keeps
  what it changed so Undo restores it while nothing else changed the same
  field.
- **Search terms are measured, not guessed** (`sources/terms.rs`). The
  tool `check_search_terms` runs up to eight terms against the enabled
  recipe sources right now, in the plan's places, with the same pages,
  remote filter and exclusions as a scan (a feed source is read once and
  filtered per term). Per term it returns `found` (one per address;
  `more` when a last page was full), `new` (not known to Questr: same
  check as a scan), `onlyThis` (no other term of the call found it) and
  five examples. Nothing becomes a job. Results are kept a day under the
  `term_checks` settings key. `save_review` refuses an idea that adds a
  term not checked in that day, and stores the checks of its terms in
  `ideas.evidence`, so the card shows the numbers and examples.
- Ideas that need facts from the user carry a question; answering opens
  an Assistant chat with the idea as context, and the Assistant makes the
  change the usual way.
- Dismissed ideas are shown to the next review, which does not repeat
  them. Ideas the profile now fulfils are resolved by the next review.
- The scanner queues a review after the setup when the profile or plan
  changed, five new ratings, or five jobs applied or dismissed since the
  last one (at most daily), and at least weekly. Nothing runs while
  Questr is paused.

### Chat assistant

The web UI has a chat with an agent that knows the user's profile, rules and
jobs. The user gives feedback in plain words, and the agent changes the data
through Questr's MCP server. For example:

- "I don't want jobs like this" → adds a rule, rejects similar open jobs.
- "This cover letter is too formal" → updates the writing preferences and
  writes the letter again.
- "I now also speak Spanish" → updates the profile.

Each change appears in the chat as a short summary with an **Undo** button.
Opening the chat from a job or an application gives the agent that item as
context. Quick buttons on a job ("doesn't fit" plus a reason) use the same
path.

The chat is one Codex thread that is resumed for each message. It uses one
text-only slot, not a browser slot.

How it works today (`backend/src/assistant/`):

- A chat has its own MCP URL (`/mcp/{token}`, like a step) and its own
  Codex thread. The first message starts the thread (`thread/start`); later
  messages start a new turn on it, after `thread/resume` if the app-server
  was restarted. A message sent while the agent still works is passed on
  with `turn/steer`. The agent's instructions are in `agent/assistant.md`.
- Chat tools: `get_profile`, `update_profile`, `list_jobs`, `get_job`,
  `add_job`, `rewrite_documents`, `save_general_cv`, `list_extra_documents`,
  `read_extra_document` and `make_smaller_copy`. `rewrite_documents`
  queues a run with only the cover letter and/or CV step and a note for the
  writer. `save_general_cv` renders a CV for no particular job (same
  template) into `profile_documents`; the chat and the Profile page link to
  the PDF.
  `read_extra_document` accepts a Profile document ID and a one-based
  page number. Poppler reads the original from SQLite through stdin and
  returns bounded text and a JPEG of the page to the Assistant. The Questr
  chat log records the tool name only. The page is part of the Codex turn.
  `make_smaller_copy` makes the Ghostscript copy of an extra document above
  2 MB (`extras::ensure_small`) and links it in the chat; it stays
  unapproved until the user approves it on the Profile page.
- Without a CV, the agent interviews the user and reads the links they give
  (company site, GitHub API, portfolio) with `curl`. It takes over only
  what clearly belongs to the user and asks otherwise. Pages behind a login,
  like LinkedIn, need the user to paste the text.
- `update_profile` stores the old and new value of every changed field in
  `profile_changes`. Undo puts the old values back, but only if those fields
  have not changed again since. The agent is told about an undo with the
  next message.
- The user can attach a CV (PDF or text). The backend reads a PDF with
  `pdftotext` and gives the text to the agent with the message.
- **New chat** starts a new thread. Old chats stay in the database; the
  page lists them (`GET /api/assistant/chats`) and can open, continue or
  delete them. The page's current chat is the one used last
  (`chats.updated_at`, set when the user writes).
- The improvement wizard sends every answer to one chat
  (`POST /api/ideas/{id}/discuss` with `chatId`); the agent is told that
  the user does not watch it, so it applies answers without asking back.

It is called **Assistant**, not "setup agent". The setup wizard uses it, but
it is a general assistant: the user can talk with it about the CV, the
profile, applications, jobs and settings at any time.

### Approvals

Each kind of action has its own setting: **Automatic**, **Ask me** or
**Never**. Defaults:

| Action                                        | Default   |
|-----------------------------------------------|-----------|
| Search and score jobs                         | Automatic |
| Write cover letter and CV                     | When you apply |
| Gmail draft (only an approved application by email is sent) | Automatic |
| Submit an application                         | Ask me    |
| Apply to good matches (Settings → Automation) | Never (only on a click; Prepare writes documents ahead) |

**Applying to good matches** (`automation.rs`). Questr never applies by
itself. An application often needs the user (a login, a captcha, a
question the profile cannot answer), and in the background it would wait
on Needs you for hours. So the loop only searches and scores; an
application starts only on a click (Apply on a job, Apply to all on
Matches, Apply on Needs you). When a run that only scored a job ends with
at least the minimum score, the setting `approvals.applications` decides:

- **Never** (On click, the default): nothing; the job is listed under
  Matches.
- **Ask** (Prepare): a run writes cover letter and CV, and the job gets
  `approval = 'waiting'`. Needs you lists it under "Ready to apply" with
  Apply, Fill in only and Not this one (`declined`).

Older versions had **Automatic**, which applied by itself. A stored
`automatic` is read as `ask`, and saving it is refused. The `runs.auto`
column and `approval = 'auto'` stay only on old rows.

**The loop and catching up.** Search → triage → score → the setting
above is one chain: triage queues a score run for each kept job (`found`),
and `after_run` decides when it ends. Two things can break the chain, and
`automation.rs` mends them:

- `requeue_unscored`: kept jobs whose last run was cancelled (by "Stop
  everything" or a Stop click) get a new score run. Resume calls it; failed
  runs are left alone (they wait on Needs you with Retry).
- `decide_matches`: matches scored while Applying was On click
  (`approval IS NULL`) go through the same decision as a fresh score.

**Run now** (`POST /api/activity/run-now`, the button in the sidebar's
status card) does all of it at once: resume, search every source (and
check the inbox for job alerts), `requeue_unscored`, `decide_matches`. It
never applies.
The Jobs page also has bulk actions: `POST /api/jobs/score` (`unscored`:
the kept jobs without a score; `matches` or `below`: the open scored jobs
of that tab again, after a profile change, with their waiting approvals
reset; `all`: both), `POST /api/jobs/apply-matches` (Apply on every open
match not declined and without work queued) and `POST
/api/jobs/archive-below` (every open job under the minimum score becomes
`archived`).

**Replies to employers are never automatic** (`mail/reply.rs`). A mail
that needs the user waits on Needs you. "Suggest a reply" takes the
user's instruction ("send my certificates again", or none) and starts a
`reply` task: it gets the mail, the profile and the files (the job's CV
and cover letter or the general CV, and the extra documents) in its own
folder, may only read mail, and saves a suggestion with `propose_reply`
(recipients, subject, text, signature, attachments, up to three tips) in
`emails.reply_draft`. The user edits subject and text, asks for changes
(a new task that gets the previous suggestion and the user's words) or
discards it. `POST /api/mail/{id}/reply/send` sends it, without an agent,
in the mail's conversation and marks the mail done.

Approval happens **before** the form is filled in, not at the submit button.
The user approves the whole package (job, cover letter, CV and the planned
answers). The agent then fills in and submits the form in one go. That way no
tab stays open for hours waiting for a click. The agent stops in the browser
only for things that need the user right then, such as a login or a captcha.

Safety rules that always apply:

- No second application to the same job. The agent checks before it submits
  and clicks submit only once.
- The agent never invents facts. When the profile lacks an answer, it asks.

### Missing facts

When a form asks for something not in the profile (notice period, salary for
this job, work permit), the agent asks the user once with `ask_user`. The
answer is saved and used for later forms. Saved answers can be viewed and
edited in the profile.

### Documents

- Generating a tailored CV for each job is a core feature, not an extra.
  The master CV lives in the profile, and the user can change it in the
  Assistant chat ("add my new job", "make it one page").
- The posting determines `applicationFormat` in `format.rs`. A `cover_letter`
  step writes a conventional letter or a short response with a sentence
  limit. A CV-only posting skips this step. Both compact formats expose
  only the CV attachment. A short answer travels as text and its PDF
  serves as a preview. The writer returns structured data through
  `save_cover_letter`, `save_short_answer` or `save_cv`. The backend turns it into a PDF with
  Typst, from templates in `backend/templates/`.
- Typst runs as a Rust library inside the backend: an in-memory Typst
  "world" with the template, the data as `data.json`, and fonts (Inter
  from `backend/fonts/`, built into the binary under the SIL Open
  Font License, then Typst's built-in fonts and the system fonts as
  fallbacks). No extra process and no files on disk. Text from the agent is
  data, never Typst markup, so it cannot break the template.
- The tool rejects empty bodies and overlong PDFs before storage. A cover
  letter must fit on one page and a CV on two. The agent shortens the
  document and tries again. For a sparse second page the renderer
  tries a compact layout and rejects remaining spillover.
- Each job writing step stores a private draft in `writing_drafts`.
  A fresh reviewer thread gets the draft, job and profile through MCP
  and images of every page via `pdftoppm`. Each turn rotates the step
  token. The pipeline passes the ordered corrections from this step to
  each subsequent reviewer. A rejected review can trigger up to three
  revisions for a CV or two for a letter or short answer, within the same
  step deadline.
  After a successful review turn, `review::finish` publishes the approved
  draft and verdict together. Failed attempts leave prior versions intact.
  General profile CVs use the separate Assistant workflow.
- Every version is kept: the PDF, its source data, the job and the run it
  belongs to.
- The user's handwritten signature (drawn once on the Profile page, a PNG
  in the `signature` table) is served to Typst as `/signature.png`: above
  the name in cover letters, next to place and date at the end of German
  CVs (which have no place and date line without one). When it changes,
  the newest documents of jobs not applied to yet, and the newest general
  CV, are rendered again from their data as new versions, unless that
  makes them a page longer. Sent documents stay as sent.
- The UI shows a preview right away: on the job page, in the approval queue
  and in the run history. Older versions of a job's documents are one click
  away.

### Job search

The backend searches job sites on its own. Agents only help where judgment
is needed, so a normal search costs no tokens.

```
search plan ──► scan each source ──► new listings ──► triage ──► pipeline
(terms ×        (HTTP, no agent;      (deduplicated,   (agent,     (score only;
 places)         web search: agent)    status "new")    in batches) documents when
                                                                    you apply)
```

- **Search plan:** up to 6 terms (job titles) and up to 3 places (a city
  with a radius, or remote), plus words that leave a listing out. Every
  source runs each term in each place. The Assistant builds it from the
  profile (`save_search_plan`); the Sources page edits it.
- **Recipes:** a source is read with a recipe, data instead of code per
  site: the address of one result page with `{query}`, `{location}`,
  `{radius}` and `{page}`, the format (JSON API or HTML page), and where the
  listings are (a dot path to the list and a template per field, or a
  regular expression for listing links). Recipes use no logins and no
  cookies. A recipe without `{query}` is a feed; Questr then keeps listings
  whose title matches a term.
- **Known sites** come with a recipe (`sources/presets.rs`), chosen for
  Germany and remote work: the Bundesagentur für Arbeit (its public API,
  without private recruitment agencies, postings of the last 14 days),
  StepStone (HTML search pages; home office filter for remote), Arbeitnow
  (a feed), Workable and FreeHire (public APIs, all of Germany, because
  Workable matches cities only exactly), Berlin Startup Jobs (the site's
  WordPress API) and Himalayas (remote jobs open to people in Germany).
  Indeed blocks requests without a browser, so it is a browser source. We
  Work Remotely answers Questr with a Cloudflare check and is left out;
  Questr does not get around such checks. An ignored test
  (`live_presets_find_listings`) runs every preset against the real site.
- **Arbeitsagentur postings:** the board's web page shows the employer's
  contact data only after a captcha. Questr reads such a posting through
  the board's public details API instead (`sources/bundesagentur.rs`, on
  `get_job` and `get_application`): the full text, the same posting on
  another site (`jobs.apply_url`) and the website of the employer or
  agency that placed it (`jobs.company_site`). The apply step tries
  those, and an address in the text, before it opens the board's page
  and asks the user to solve its captcha.
- **Finding new sites:** **Find sites** on the Sources page starts a
  `discover` task (skill `find-sources`). The agent looks for job boards
  that fit the user's field, region, remote wish and languages, checks
  that each lists current fitting postings, and saves up to 8 with
  `suggest_sources` (name, address, why). They are listed with **Add**
  (learned like any address, or its preset) and dismiss; a host the user
  has, was offered or dismissed is never suggested again
  (`source_suggestions`).
- **Learning a site:** for any other address, a `learn` task asks an agent
  to find a way in: a JSON API first (in the page's scripts, embedded data,
  or documentation found by web search), then server-rendered HTML. The
  agent saves the recipe with `save_source_recipe`; Questr runs a test
  search with it at once and saves it only when it finds listings. The
  answer shows the agent the listings, or why nothing was found (the HTTP
  status, the keys of the answer, links on the page), so it can fix the
  recipe; 8 checks per task. A site that needs a browser or a login is
  reported with `report_blocked`, and the source shows why. This idea comes
  from AutoJob's source trials.
- **Sites that refuse plain requests:** `recipe::Fetcher` reads result
  pages over HTTP. When an HTML page answers 401, 403, 429 or 503, or is a
  bot check that a normal browser passes by itself (Anubis, Cloudflare's
  "Just a moment", DataDome), it loads the page in a background tab of
  Questr's Chrome instead (`Browser::load_html`, up to 45 s) and reads the
  links from there; further pages of that host in the same run go to Chrome
  directly. Questr does not solve captchas or disguise itself. A check that
  stays in Chrome ends the scan and sets `sources.check_url`; the source
  then shows on **Needs you** with **Solve in the browser** (the address in
  a new tab) and **Search again**. The user's pass is kept in the browser
  profile; the next good scan clears `check_url`.
- **Places change:** a recipe is stored with the plan's places it was
  learned for (`sources.learned_places`). When the user or the Assistant
  saves a plan with other places (city or radius), every learned recipe
  that has no `{location}` placeholder and was made for other places is
  learned again; the learning prompt asks the agent to fit it to the new
  places. Known sites take the place as a parameter and are left alone.
- **Browser sources:** sites that need a login or a real browser
  (presets: LinkedIn, XING and Indeed; or a learned source that failed, with
  **Search in the browser**). A `browser_search` task (skill
  `search-browser`) searches the site in Questr's Chrome with the user's
  session, once a day, and reports postings with their full text, because
  the page may need a login to read again; scoring then uses that text. It
  shares the browser slot with applications. If a login is still needed
  after trying a saved login,
  the agent calls `report_login_needed`; the source then says "Needs your
  login" until a search works again. The user logs in on the Browser page.
- **Web search source:** an agent searches the web for postings on
  companies' own career pages, once a day, and reports them with
  `report_jobs`.
- **Job alerts by email:** a source of kind `email` (preset
  `email_alerts`, `sources/alerts.rs`) with no schedule and no agent run
  of its own. The web app hides it from the source list and the preset
  grid and shows it as a switch in the Email card (the switch adds the
  source the first time, then turns it on and off). While it is on, each inbox check also reads the job alert
  mails of its window (`mail_read` with `links: true`, because alert
  mails often carry their links only in the HTML) and reports their jobs
  with `report_alert_jobs`, at most 80 per check (the first check reads
  only the last 7 days of alerts). Each check is one scan of the source:
  `searches` counts the alert mails, `found` the jobs, `new` the new
  ones. Questr cleans the links itself: LinkedIn, Indeed, XING, Glassdoor
  and StepStone links become the posting's own address; any other link
  is followed through its redirects (public web addresses only, no page
  is read) until it reaches a posting, and loses its tracking
  parameters. The jobs then go the usual way (duplicates, triage,
  scoring). A LinkedIn or XING job without text is scored in Questr's
  Chrome, where the user is logged in; that score step takes the browser
  slot like an application. **Check now** on the source, and **Search
  now**, start an inbox check.
- **Scans:** every few hours (a setting; 0 = only on request), one source
  after the other, with a short pause between requests. Each search reads
  up to 5 result pages and stops at a page with nothing new; one scan takes
  at most 150 new listings. A remote search keeps only listings that say
  remote work is possible, when the site says it at all.
- **Duplicates** are dropped before they cost anything: same link, same id
  on the same site, or the same company, title and place (normalised:
  gender tags and legal forms removed). A job the user adds gets the same
  key once it is scored.
- **No second application:** a job that is the same job (company, title
  and place) as one marked applied is not offered for approval, its Apply
  is refused, and the apply agent stops at `get_application`. The job page
  and the approval card name earlier applications: the same job under
  another address, or other jobs at the same company (a note only).
- **Triage:** new listings wait as `new`. A `triage` task gets up to 40 at
  a time with title, company, place and the start of the text, and keeps
  or skips each with a short reason (`save_triage`). Kept jobs go into the
  pipeline, skipped ones stay in the job list (hidden by default) so they
  are not found again.
- **Documents when applying:** a new job's run only reads and scores it.
  The requested documents are written and reviewed in a second run when
  the user wants to apply (the job’s Write button or the Assistant’s
  `rewrite_documents`), so no tokens go into jobs nobody applies to.
- **Minimum score:** scored jobs from this score on (a setting, 70 by
  default) are listed under "Matches" on the Jobs page.
- **Marks:** the user marks a job `applied` (also when they applied by
  hand), `dismissed` or `archived` (put away without a verdict; "Archive
  all" on Below archives every open job under the minimum score), or
  opens it again. Marking stops its queued or
  running work. Marked jobs stay in the database, so the search does not
  find them again. Scoring never overwrites a mark.
- **Account usage.** The usage panel calls `GET /api/codex/usage` on
  demand and every 30 seconds while open. It reuses results for 15 seconds.
  The backend can call `account/rateLimits/read` while paused without
  starting a turn or changing the queue. Only the Codex windows of 300
  and 10,080 minutes are exposed, as percentages used and optional Unix
  reset times. Missing windows remain unavailable.
- **Codex usage limits** persist the first terminal quota message in the
  `paused` setting. Both schedulers stop dispatching work, including
  manual searches. Active turns can finish. Unfinished scoring, document
  work and source tasks return to the queue with their existing IDs.
  Completed steps are preserved. An application turn with an uncertain
  outcome needs manual review. Chat messages are never replayed.
  `POST /api/runs/retry-limited` also recovers older visible limit failures
  across all pages in one transaction. It excludes application runs,
  superseded runs and mixed errors, and preserves a manual stop.
- **Stop everything:** the Activity page stops every run and agent task and
  pauses Questr (a `paused` row in `settings`). While paused, no run, scan
  or task starts, except what the user starts by hand: "Search now" (the
  sources it sets to `next_scan_at = 0`; their agent tasks and the inbox
  check carry `manual: true`) and reply suggestions. New listings wait
  unsorted and unscored. Resume starts everything again.
- **Agent tasks** (`learn`, `search`, `browser_search`, `triage`) are like pipeline steps:
  one Codex turn each, their own MCP token and tools, a live log, stop and
  steer. At most two run at once, learning first.

### Job tracking

- Each job has a status: new (found by the search, waiting for triage),
  skipped (sorted out in triage), found, scored, rejected, ready for
  approval, applied, interview, offer, declined.
- Duplicates are dropped: the same job found again (same URL, same id on
  the same site, or same company, title and place) is ignored.

### Run history and costs

Every agent run is logged with its steps, its transcript, its documents and
its token use. The UI shows the history per job and for all runs.

### Problem log

The backend logs with `tracing`. Next to the console output, a second layer
(`backend/src/logs.rs`) keeps every warning and error from any crate, plus
`questr::*` info lines, in `<data>/logs/questr.log` as JSON lines (rotated
at 5 MiB, two old files kept) and the last 2,000 lines in memory.

- Panics go through a panic hook into the log (`questr::panic`).
- Failed job steps and failed source tasks are logged as warnings, with
  their ids, so their errors show up outside the step log too.
- The web app reports its own problems to `POST /api/logs/client` (target
  `web`): React render crashes (an error boundary around each page), script
  errors and unhandled promise rejections, and API requests refused with a
  4xx. The backend limits these to 30 per minute; the web app drops repeats
  of the same message within 15 s.
- `GET /api/logs?level=warn|info` serves the lines, `GET /api/logs/download`
  the files as text, `DELETE /api/logs` clears them. `/api/status` carries
  `lastProblemAt`, which drives the sidebar's "new" badge on **Logs**.

### Notifications: only in the web UI

There are no push messages, emails or chat bots. The dashboard has a
"Needs you" area with everything that waits for the user: approvals,
questions, logins and failed steps.

### Backups

- `/data` (database, documents, browser profile, Codex login) should be on
  fast storage.
- Questr writes regular backups to a second volume, `/backups`, which the
  user can mount on any disk, for example a large HDD. Schedule and number of
  backups to keep are settings.
- The browser profile and the Codex login hold sessions. Backups of them are
  as sensitive as passwords.
- A new version runs its database migrations on start. It makes a backup
  first.

## Open questions

- Which LLM providers should we support besides OpenAI (through Codex)?
