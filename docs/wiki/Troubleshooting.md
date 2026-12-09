# Troubleshooting

When something does not work, start with the **Logs** page. It usually says
what went wrong, so you do not have to search for it.

## The Logs page

**Logs** (sidebar, under *Set up*) lists the warnings and errors of the
whole app, newest first:

- the backend: failed searches, failed job steps, mail problems, crashes;
- the agents: a step or task that failed, with its error;
- the web page itself: a page that crashed, a script error, or a request
  the backend refused.

When a new warning or error comes in, the sidebar shows a red **new** badge
next to **Logs** until you open the page.

On the page:

- **Problems** shows warnings and errors (the default). **Everything**
  also shows Questr's normal info lines (start, stop, what it is doing).
- The filter box searches the text and the area (Email, Job search, Jobs,
  Browser, AI agent, Web page, …).
- Click a line for its details: the full message, the fields (job id,
  step, source, stack trace) and a **Copy** button.
- **Copy shown** copies every line you see. Paste it into a bug report.
- **Download** saves the whole log as a text file.
- The trash icon clears the log, for example before you reproduce a
  problem.

The line at the top counts the errors and warnings of the last 24 hours.

## Where the log is kept

| What | Where |
|---|---|
| Log file | `/data/logs/questr.log` in the container (one JSON object per line) |
| Older logs | `questr.log.1`, `questr.log.2`. At 5 MiB the file moves on, so the log never takes more than ~15 MiB. |
| Console | `docker logs questr` shows the same lines and more |

To copy the file out of the container:

```sh
docker cp questr:/data/logs/questr.log .
```

To see more detail in the console, set `RUST_LOG`, for example
`RUST_LOG=debug,sqlx=warn` in `compose.yaml`. The log file always keeps
warnings and errors from everything, plus Questr's own info lines.

## Common problems

**"Questr's AI is not signed in."** Nothing is searched, scored or written
until you sign in. Open **Setup** and sign in with ChatGPT or an OpenAI API
key.

**A source shows *Failed*.** The card on the **Sources** page says why. A
site that changed often works again after **Learn again**. LinkedIn and
XING need you to log in once on the **Browser** page.

**A job stopped with an error.** It is on **Needs you** under *Failed*,
with **Retry** and **Show the log**. The error is on the Logs page too.

**A page is blank or says "This page ran into a problem".** Reload it.
The crash is in the log (area *Web page*), with the details needed to fix
it.

**No new jobs.** Check on **Sources** that at least one source is on and
that you have search terms. **Settings → Job search** shows how often
Questr searches (0 means only when you press **Search now**).

## Reporting a bug

Open an issue on GitHub with:

1. what you did and what you expected;
2. the lines from the Logs page (**Copy shown**, or **Download**);
3. your Questr version (in the log's first lines: `starting Questr …`).

The log can contain job titles, company names and email subjects. Look
through it before you post it.
