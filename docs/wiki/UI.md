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

## Sources

One row per job site:

- On/off switch, logged in or not (with **Log in** → live view).
- While scanning: "Now: reading listing 4 of 19", page, new and excluded
  listings.
- Otherwise: last scan, next scan, interval, **Scan now**.
- Search terms shared by all sources, with an override per source.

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
