# Web UI (draft)

Goal: the user opens the web UI and sees at once what the agents are doing
right now, what they did, and what waits for the user.

Some ideas come from looking at AutoJob's screens (sidebar with live badges,
a scored job table, live status per source). Questr has its own design and
code; nothing is copied from AutoJob.

## Layout

A sidebar on the left, the page on the right. Dark theme first.

Keep it clear: few pages, one purpose each, the most important thing at the
top. No page needs a manual to understand.

Sidebar:

| Entry          | Badge                                  |
|----------------|----------------------------------------|
| **Needs you**  | number of open items, highlighted      |
| **Activity**   | "3 running"                            |
| **Jobs**       | number of new jobs                     |
| **Sources**    | "2 scanning"                           |
| **Assistant**  |                                        |
| **Profile**    |                                        |
| **Settings**   |                                        |

At the bottom of the sidebar, a status card:

- Browser: off / idle / 2 tabs open, with a **Live view** button
- Codex: logged in or not
- Memory: used of the container limit

## Activity (the live pipeline)

The main page while agents run. It shows everything that runs or waits, live.

One card per worker:

```
Senior Backend Engineer @ Example GmbH                     12 min
 ✓ Score 84/100   ✓ Cover letter   ⟳ CV   ○ Application form
 Now: writing the "Experience" section of the CV
 [Watch browser]  [Open job]  [Stop]
```

- The step row shows the pipeline of this job: done, running, waiting,
  failed.
- The "Now" line comes from the live Codex events (see "Driving Codex" in
  the architecture page).
- **Watch browser** opens the live view on the tab of this step.
- Clicking a card opens the **worker view**:
  - a live terminal-like log of the running step: the agent's messages,
    commands and tool calls as they happen;
  - a **steer** box under the log: a message typed there goes straight into
    the running turn ("skip the cover letter, the form has none");
  - **Stop**, and the browser live view next to the log for browser steps;
  - the earlier steps of this job with their documents and token use.

Below the cards:

- **Queue:** steps waiting for a worker or a browser slot, in order.
- **Recent:** finished and failed runs of the last hours.

## Needs you

Everything that waits for the user, oldest first:

- Applications to approve: job, score, cover letter and CV preview, planned
  answers. Buttons: **Approve**, **Edit**, **Reject**.
- Questions from `ask_user` ("What is your notice period?"). The answer is
  saved for later forms.
- Logins and captchas: opens the live view on the waiting tab.
- Failed steps: reason, **Retry**, **Skip**.

## Jobs

A table of all jobs:

- Columns: position (title, company, site, place), score with a short
  reason, status, last activity.
- Filter chips with counts: All, New, Ready for approval, Applied,
  Interview, Rejected by me.
- Sorting by score or date, search, keyboard shortcuts (j/k to move, Enter
  for details).
- A click opens a side panel: the listing, the score and why, the timeline
  of all steps, and a quick preview of the cover letter and CV of every run.
  Feedback buttons ("doesn't fit" plus a reason) go to the same path as the
  chat.

## Assistant

The conversation shows an activity list alongside its answers. Tool calls,
loaded skills, commands and web searches can be expanded to inspect their
details. The current action is shown while the Assistant is working. Job run
logs show the workflow skill used for each step and label tool calls and
skill reads separately.

## Sources

What Questr searches for, and where.

- **What to search for** (the search plan): up to 6 search terms (job
  titles), up to 3 places (a city with a radius, or remote) and words that
  leave a listing out. Every source runs each term in each place. A button
  opens the Assistant, which builds the plan from the profile.
- **Sources**, one card per job site: status (learning, active, failed,
  paused) with an active toggle, how it is read (JSON API, HTML page, feed),
  the last search ("12 found, 3 new"), the next one, **Search**,
  **Learn again** and remove. While an agent learns a site, its live log is
  open on the card.
- **Email** uses the Gmail plugin in Codex CLI. Its card opens the Assistant
  to install the plugin and links to the Gmail draft approval setting; Questr
  does not connect to mail itself.
- **Add a source** by its address. Known sites (Bundesagentur für Arbeit,
  Arbeitnow, the web search) are offered with one click.
- **Sorting new jobs**: the triage runs with their result ("14 kept, 26
  skipped") and their logs.
- **Search now** in the header searches all sources at once.
- Later: logging in to sites through the live browser view.

## Documents

There is no separate documents page. Cover letters and CVs show where they
belong: in the job panel (all runs, newest first), in the worker view, and
in the approval items. A click shows the PDF at once. The master CV is in
the profile.

## Assistant

The chat assistant from the architecture page. It is a general assistant,
not only for setup. It can be opened as a side panel from any job or
document, with that item as context.

## Profile and Settings

- **Profile:** CV, experience, skills, job preferences, rules, writing style,
  saved answers. "Improve with the Assistant" button.
- **Settings:** approvals per action, workers and browser slots (with the
  recommended values), schedules, backups, Codex and Gmail status.
