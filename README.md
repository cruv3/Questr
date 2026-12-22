# Questr

**A self-hosted AI assistant for your job hunt.** Questr finds jobs, ranks
how well each one fits you, writes a tailored cover letter and CV, and fills
in application forms in a browser you can watch. It runs on your own
computer in one Docker container, and it never sends anything unless you
start it.

![Questr's Jobs page: found jobs, scored against your profile](docs/images/jobs-night.png)

> **Status:** in active development. Everything described here works today.
> Expect rough edges and changes between versions.

## Contents

- [What it does](#what-it-does)
- [What you need](#what-you-need)
- [Install](#install)
- [Set up Questr](#set-up-questr)
- [Every day](#every-day)
- [Optional extras](#optional-extras)
- [Safety and privacy](#safety-and-privacy)
- [Update, data and backups](#update-data-and-backups)
- [Configuration](#configuration)
- [Troubleshooting](#troubleshooting)
- [Development](#development)
- [License](#license)

## What it does

- **Finds jobs** on a schedule: the Bundesagentur für Arbeit, Arbeitnow,
  StepStone and other job boards, a web search, LinkedIn, XING and Indeed
  with your own login, and job alert emails. Point it at any other site and
  an agent learns how to read it. Questr can also suggest new sites.
- **Scores** every job against your profile and against what it learned
  when you rated example jobs, and tells you why a job scored as it did.
- **Writes and reviews** a tailored CV and the application text the employer asks for.
- **Applies** for you: fills in the application form in its own browser,
  which you can watch live, or sends the application by email from your
  own mailbox. When it needs a fact, a login or a captcha, it asks you.
- **Tracks replies** in your inbox and marks rejections, interviews and
  questions on the job.
- **Suggests improvements** to your profile and search now and then.

Questr never sends an application or an email unless you start it.

Questr uses GPT-6 Luna with high reasoning effort for job searches, source
discovery, initial screening and scoring. GPT-6.1 Terra writes and reviews
CVs, letters and short answers. Other tasks keep the Codex default.
The step or task log shows the model Codex selected.

Hover over **Usage** next to **AI (Codex)** or tap **Usage** beside the
logo on mobile. When Codex reports limits for your account, the panel
shows how much of your five-hour and weekly allowances you have left and
when they reset in your time zone. Checking usage leaves paused jobs in
the queue.

## What you need

- A computer that runs Docker (Linux, macOS, or Windows with Docker
  Desktop) with about 3 GB of free memory.
- A **ChatGPT account** with Plus, Pro or a business plan, or an **OpenAI
  API key**. Questr's agents run on the [Codex CLI](https://github.com/openai/codex),
  which uses that account.
- Your **CV** as a PDF or a text file. Without one, Questr builds your
  profile with you in a chat.
- Optional: an **email account with IMAP and SMTP** (Gmail with an app
  password, GMX, Web.de, Posteo, your web host, …). Microsoft mailboxes
  (Outlook, Hotmail) are not supported.

## Install

```bash
git clone https://github.com/cruv3/Questr.git
cd Questr
docker compose pull
docker compose up -d
```

This downloads the ready-made image (`ghcr.io/cruv3/questr`, for amd64 and
arm64) and starts it. Then open **http://localhost:8080**.

If port 8080 is taken, pick another one:

```bash
QUESTR_HOST_PORT=8096 docker compose up -d
```

To stay on one release instead of the newest, set `QUESTR_VERSION`, for
example `QUESTR_VERSION=0.1.0`. To build the image yourself from the code,
run `docker compose up -d --build` instead (takes a few minutes).

## Set up Questr

Questr opens on the **Setup** page until you finish it. It takes about 20
minutes, most of it rating a few jobs.

1. **Sign in.** Click **Sign in with ChatGPT**. Questr shows a link and a
   code: open the link, sign in and enter the code. The page notices the
   sign-in by itself. If ChatGPT says device codes are turned off, turn on
   "device code authorization" in ChatGPT's security settings and try
   again. To use an API key, click **Use an OpenAI API key instead**.
2. **Profile & search.** Drop your CV and Questr fills in your profile.
   Say in your own words what you look for ("backend jobs, remote or near
   Cologne, no consulting"). Click **Build from my profile** and check the
   search terms and places. Under **Where to search**, add at least one job
   site with **Add**: the Bundesagentur für Arbeit, StepStone and Arbeitnow
   need no login. Questr needs a CV, search terms and a job site before it
   can find jobs, so the setup cannot be finished without them.
3. **Rate jobs.** Questr shows found jobs one by one. Swipe right if you
   like a job, left if not, and say why with a chip. After five or more
   ratings, click **Learn from … ratings**: Questr writes down rules it
   uses to score new jobs. You can edit or remove each rule.
4. **CV & letter.** Questr drafts an application for one good match. Use
   the chips or chat to request changes before approving the documents.
5. **Done.** Click **Finish and start Questr**.

Questr searches for new jobs and scores them on its own, but it never
applies by itself: an application often needs you (a login, a captcha, a
question), so it starts only when you click. Click **Apply** on a job, or
**Apply to all** on **Jobs → Matches**. Under **Settings → Automation**,
**Applying** is *On click* (the default) or *Prepare* (Questr writes
and reviews applications for good matches in advance, and you approve each one on
**Needs you**). Mail to employers never goes out by itself: on
**Needs you**, click **Suggest a reply** (say what to answer, or leave it
empty). Questr shows the reply with tips; edit it, ask for changes, or
click **Send**. Or answer it yourself.

Then, on the **Profile** page under **Extra documents**, upload your job
references, degree certificates and transcripts as PDFs. Questr adds them
to every application whose form or email can take them, also when the
posting calls them optional.

You can ask the **Assistant** to check a certificate, compare a transcript
with your CV or suggest corrections. It can read individual pages,
including scans. Ask it to save the changes you want. You can undo them
in chat.

Under **Signature**, sign once with your mouse, a pen or your finger.
Questr puts it above your name in cover letters and next to place and date
on German CVs.

## Every day

| Page | What it is for |
|---|---|
| **Needs you** | Look here first: questions from a running application (a fact, a login, a captcha), jobs ready to apply (when Applying is *After approval*), replies from companies (let Questr answer them with your instruction), job sites that stopped at a captcha (**Solve in the browser**, then **Search again**), failed runs with **Retry**. |
| **Jobs** | Every job Questr found, best matches first. Open one to see why it scored as it did, write the documents, or apply. **Apply with Questr** fills in and submits the form; **Fill in only** leaves the submit to you. Mark jobs you applied to by hand as **Applied**. |
| **Activity** | What the agents do right now, with a live log, and what they did in the last 24 hours. |
| **Assistant** | A chat for anything else: "make my CV shorter", "add Python to my skills", "write a reply to this mail". |
| **Browser** | Questr's browser, live. Watch an application, take over for a captcha, or log in to a site. |
| **Ideas** | Suggestions for your profile and search, with grades per area. |

Settings, the theme (Night, Day, Nord) and the **Logs** page are in the
sidebar under *Set up*.

### When you reach your Codex usage limit

Questr pauses new work and keeps the queue, even across restarts. Open
**Needs you** or **Activity** to see the reset message. When you have
usage available again, click **Retry all**. This resumes the queue and
retries earlier scoring and document runs that failed at the limit.
If you see **Resume** instead, there is no queued work to retry.

Check any interrupted application before retrying it individually. Questr
keeps failed applications out of the batch to avoid submitting twice.
Send interrupted chat questions again after resuming.

### Check a match before writing

Open a scored job and expand **Requirements and CV evidence**. Questr
pairs up to five important parts of the posting with excerpts from your
master CV. Check the original context, especially for transferable skills.
An open question means the CV lacks evidence. **Discuss gaps with the
Assistant** opens an editable message with the job attached.

A confirmed conflict with a required qualification limits the score to
39. A partly supported or unverified requirement limits it to 84, as
does a list of core tasks with no direct match. Missing bonuses alone
have no such limit. Scores describe fit, not hiring odds.

Use **Score again** for older jobs or after changing the master CV or
preferences. Choose **Rewrite** on a job to update existing documents.

### Review the application

Questr looks for German and English application instructions in the
saved posting. It prepares a CV with a cover letter by default. For a
CV-only request it skips the letter. For a short response it shows
**Copy answer** and puts the text in the form or email body. In both
compact formats only the CV is available as an attachment. Double-check
the posting for unusual requests or additional required files.

Each new job document gets a separate AI review of its content and
rendered pages. This sends page images, including visible contact details
and any signature, to your configured model and uses extra tokens. The
model needs image support. Each reviewer sees the earlier corrections.
Questr allows up to three revisions for a CV and two for a letter or
short answer.
If review fails, the previous version stays in place. Check the run
before using it. Expand **AI review** below the document to read the
feedback. Verify the facts yourself before applying.

## Optional extras

- **Your mailbox** (Sources page → Email card). Enter your address and an
  app password; Questr finds the server settings itself. Then it applies by
  email where a posting asks for it, reads replies, marks rejections and
  interviews, and can draft answers. The password is stored encrypted.
- **Job alert emails** (Sources page). Set up job alerts on LinkedIn, XING,
  StepStone or other sites to arrive in your mailbox; Questr reads the jobs
  out of them during the inbox check.
- **LinkedIn, XING and Indeed** (Sources page). These are searched in
  Questr's own browser. Log in on the **Browser** page.
- **Job site logins.** Open the portal's sign-in page in **Browser** and
  choose **Save login** below the address bar. Check the HTTPS address
  and employer. Enable **Allow Questr to sign in automatically** to let
  browser tasks try this login when needed. Otherwise, click **Sign in**
  yourself. Manage or forget logins in **Profile → Job site logins**.
  Forgetting a login leaves existing sessions open.
  - Use HTTPS or localhost to access Questr. Only save credentials for
    trusted sites. One account is stored per exact HTTPS origin and
    `company` parameter (required on SuccessFactors). Paths do not isolate
    accounts. Never put passwords in your CV, chat or saved answers.
  - Automatic sign-in supports standard English and German single-page
    forms. Complete multi-step sign-ins, codes and puzzles yourself in
    **Browser**. Automatic attempts are limited to one per account every
    30 minutes.
- **More job sites** (Sources page). Add a preset with one click, paste the
  address of any job site, or click **Find sites** for suggestions.

## Safety and privacy

- **Keep Questr private.** The web UI has no login, and it controls a
  browser with your logged-in sessions. Anyone who can reach the port can
  use it. Keep it on `localhost` (the default in `compose.yaml`) or a
  private network such as a VPN. Never open it to the internet.
- Protect the server and backups. Anyone with access to Questr can use
  saved logins. The database and the default key share the same volume.
  For separate key storage, provide `QUESTR_SECRET_KEY` at first setup.
  Keep the same key across updates. Changing it makes existing credentials
  unreadable.
- **You decide what is sent.** Questr sends an application or an email only
  after you start it. It never deletes mail. A plain "verify you are
  human" checkbox it ticks once, like you would; any real captcha (a
  picture, digit challenge or puzzle) it hands to you in the live browser.
- **Your data stays with you.** Everything is stored in a Docker volume on
  your computer. The material agents work on (your profile, job postings,
  mail about your job search, screenshots of application forms when a
  control is missing or blocked, and the text and images of PDF pages the
  Assistant reads) goes to OpenAI through your Codex account.

## Update, data and backups

To update to the newest release:

```bash
git pull
docker compose pull
docker compose up -d
```

The [releases](https://github.com/cruv3/Questr/releases) list what changed.

All data lives in the `questr-data` volume (mounted at `/data`): the
database, your documents, the Codex login, the browser profile with your
sessions, encrypted site logins, the default encryption key, and the log. Updates keep it.

To back it up, stop Questr and pack the volume:

```bash
docker compose stop
docker run --rm --volumes-from questr -v "$PWD":/backup alpine \
  tar czf /backup/questr-data.tar.gz -C /data .
docker compose start
```

## Configuration

Almost everything is set in the web UI (**Settings**, **Sources**,
**Profile**). The environment only covers what is needed at startup:

| Variable | Default | What it does |
|---|---|---|
| `QUESTR_HOST_PORT` | `8080` | Port on your computer (used by `compose.yaml`) |
| `QUESTR_VERSION` | `latest` | Image release to run, for example `0.1.0` (used by `compose.yaml`) |
| `QUESTR_SECRET_KEY` | made on first start | 64 hex characters; encrypts the mail password and job site logins. Without it, the key is kept in `/data/secret.key`. |
| `RUST_LOG` | `info` | More detail in `docker logs`, for example `debug,sqlx=warn` |

To reach Questr from other devices on a VPN (for example Tailscale), change
the address in `ports:` in `compose.yaml` from `127.0.0.1` to the VPN
address of your computer, or put a reverse proxy on the same private
network in front of it.

## Troubleshooting

Start with the **Logs** page (sidebar, under *Set up*). A red **new** badge
appears there when a warning or error comes in. It lists problems from the
backend, the agents and the web page, newest first. Click a line for its
details. **Copy shown** copies what you see; **Download** saves the whole
log.

The log file is `/data/logs/questr.log` in the container (one JSON object
per line; it rotates at 5 MiB and keeps two older files). `docker logs
questr` shows the same lines and more. To copy the file out:

```bash
docker cp questr:/data/logs/questr.log .
```

**Common problems**

- **"Questr's AI is not signed in."** Nothing is searched, scored or
  written until you sign in. Open **Setup** and sign in with ChatGPT or an
  API key.
- **No new jobs.** Check on **Sources** that at least one source is on and
  that you have search terms. **Settings → Job search** shows how often
  Questr searches (0 means only when you press **Search now**).
- **A source shows *Failed*.** Its card says why. A site that changed often
  works again after **Learn again**. LinkedIn and XING need you to log in
  once on the **Browser** page.
- **A job stopped with an error.** It is on **Needs you** under *Failed*,
  with **Retry** and **Show the log**.
- **A page is blank or says "This page ran into a problem".** Reload it.
  The crash is in the log under *Web page*.

**Reporting a bug:** open an [issue](https://github.com/cruv3/Questr/issues)
with what you did, what you expected, the lines from the Logs page and your
Questr version (in the log's first lines: `starting Questr …`). The log can
contain job titles, company names and email subjects, so look through it
before you post it.

## Development

Requirements: Rust (stable), Node.js 22, and the Codex CLI in the version
pinned in `docker/Dockerfile`.

```bash
# Codex keeps its login in the data folder (CODEX_HOME=<data>/codex)
mkdir -p data/codex && cp docker/codex-config.toml data/codex/config.toml
CODEX_HOME=data/codex codex login

# Backend on :8080, with its data in ./data
cd backend
QUESTR_DATA_DIR=../data cargo run

# Web app on :5173, forwards /api to the backend
cd web
npm install
npm run dev
```

- `cargo test` in `backend/` runs the tests and writes the API types for
  TypeScript to `web/src/api/generated/`. Commit them with the change.
- `npm run lint` in `web/` runs ESLint and the TypeScript check.

| Path | Contents |
|---|---|
| `backend/` | Rust server (axum, SQLite): API, pipeline, Codex client, MCP tools, mail, PDF rendering (Typst) |
| `web/` | Web app (React, Vite, TypeScript) |
| `agent/` | Instructions and skills for the agents (one skill per step) |
| `docker/` | Dockerfile, entrypoint and Codex config for the image |
| `docs/` | [Architecture](docs/Architecture.md) and [UI](docs/UI.md) notes for contributors |

## License

[MIT](LICENSE): free to use, change and share, also commercially.
