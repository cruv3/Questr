# Web UI

Goal: the user opens the web UI and sees at once what the agents are doing
right now, what they did, and what waits for the user.

Some ideas come from looking at AutoJob's screens (sidebar with live badges,
a scored job table, live status per source). Questr has its own design and
code; nothing is copied from AutoJob.

## Layout

A sidebar on the left, the page on the right.

Three color themes, picked under **Settings → Appearance** and stored in
the browser: **Night** (soft dark, based on Catppuccin Mocha), **Day**
(light, based on Catppuccin Latte) and **Nord** (cool blues, based on Nord).
**System** (the default) uses Night or Day as the computer is set. All
colors come from a few CSS variables in `web/src/styles.css`, so a theme is
one block of values. The Inter font ships with the app, so it looks the
same on every machine.

![The Jobs page in the Day theme](images/jobs-day.png)

Keep it clear: few pages, one purpose each, the most important thing at the
top. No page needs a manual to understand.

Sidebar, in three groups so a new user sees what is for every day and
what is set up once. Until the setup is finished, **Setup** sits on top,
above the groups, with a "to do" badge.

| Group      | Entry          | Badge                                  |
|------------|----------------|----------------------------------------|
| Every day  | **Needs you**  | number of open items, highlighted      |
|            | **Jobs**       |                                        |
|            | **Activity**   | "3 running"                            |
| Tools      | **Assistant**  |                                        |
|            | **Browser**    |                                        |
| Set up     | **Setup**      | "to do" until finished                 |
|            | **Profile**    |                                        |
|            | **Sources**    |                                        |
|            | **Ideas**      | number of open ideas                   |
|            | **Settings**   |                                        |
|            | **Logs**       | "new" when a warning or error came in  |

At the bottom of the sidebar, a status card:

- **Run now** (or **Resume and run** while paused): searches every source,
  starts scoring that was stopped and lets the Applying setting handle
  open matches. Below it: "next search in 3 h", "working on 5" or
  "paused".
- Browser: off / idle / 2 tabs open
- AI (Codex) shows a sign-in link until connected. Hover over **Usage**,
  focus it with the keyboard or tap it to see the percentage left and
  local reset time for the five-hour and weekly windows. On phones,
  **Usage** sits beside the Questr logo. Escape or tapping outside
  closes the panel.
- Memory: used of the container limit

While Codex is not signed in, every page but Setup shows a banner on top
("Questr's AI is not signed in") with a **Sign in** button. The Setup page
then shows the sign-in card in place of the current step: **Sign in with
ChatGPT** starts `codex login --device-auth` in the container and shows the
link and the one-time code; the card notices the finished sign-in on its
own. An OpenAI API key works too. After a sign-in the backend restarts the
Codex app-server, so the new login is used at once.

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

The page has three parts:

- **Now:** the worker cards, then the job search's running agent tasks
  (learning a site, web and browser searches, sorting new listings,
  profile reviews), with the source they belong to and what they do now.
  A click on a task opens its live log with **Stop** and a steer box.
- **Waiting:** queued agent tasks and job runs.
- **Last 24 hours:** finished runs and tasks in one list, newest first,
  with the filters **Done and failed** (the default), **Failed** and
  **Stopped**. Stopped work is what the user cancelled, so it stays out of
  the way unless asked for.

## Needs you

A Codex usage limit appears once on Needs you and Activity, with the
provider message and **Retry all**. The badge counts the group once.
**Show affected jobs** expands the earlier failures for individual
inspection. The Assistant also shows the pause while usage is exhausted.

Everything that waits for the user, oldest first. Today these are the
requests of a running application (`ask_user`), each with the job, what the
agent needs and until when it waits:

- **Log in** and **Solve a captcha:** **Open the browser** shows the live
  view on the waiting tab; **I'm logged in, continue** lets the agent go on.
- **Question** ("What is your notice period?"): an answer field. The answer
  is saved for later forms (Profile → Saved answers).
- **Check the form** (fill-only mode): the user checks the form in the live
  view, submits it there or not, and clicks **Done**.
- Every request has **Cancel application**: nothing is submitted.

Then **Ready to apply** (Settings → Automation → Applying: Prepare): good matches with cover letter and CV
written, each with its score and summary, **Apply**, **Fill in only**,
**Check the documents** (opens the job) and **Not this one**.

Then **Mail** from employers that waits for the user (interview
invitations, questions, offers, anything that needs an answer): the kind,
the job, the sender and subject, a short summary, whether a reply draft is
waiting in the drafts folder, and **Read the mail** (its full text from
the mailbox), **Suggest a reply** (an optional instruction such as "send
my certificates again"; Questr shows the reply in the card: subject and
text to edit, signature, attachments and up to three tips, with **Send**,
**Ask for changes** and **Discard**; nothing is sent before **Send**),
**Open in Gmail** (Gmail
mailboxes only), **Open the job**, **I'll do it myself** and **Already
done**.

Below them, **Failed:** the newest run of an open job that failed, with
the step, its error, **Retry**, **Show the log**, **Open the job** and
**Hide**. The sidebar badge counts requests, jobs ready to apply, open mail and failed runs.

## Browser

Questr's Chrome streams the selected tab. The toolbar offers back,
forward, reload, zoom, fit and an expanded view (Esc to exit). Opening
a tab selects it and focuses the address bar. Open requests appear above
the view. A handoff selects the requested tab once. After a manual switch,
**Return to requested tab** brings it back.

Clicks, typing, scrolling and pasting go to the page. On a phone, swipe
to scroll at fit size. When zoomed in, drag to pan and use the scroll
buttons to move through the page. To type on a phone, select a field on
the page, open the keyboard bar and press **Insert**. The bar masks the
text and clears it after insertion.
The HTTPS tab's address bar offers **Save login** or **Sign in** and a
link to **Profile → Job site logins**. The user can add or replace a
username and password, enable automatic sign-in or forget the entry.
The list only shows the portal, employer scope and automatic setting.
For codes, puzzles and unsupported forms, the user takes over.

## Jobs

A table of all jobs:

- Columns: position (title, company, site, place), score with a short
  reason, status, last activity.
- Tabs with counts: Matches (from the minimum score), Below it, Not
  scored yet, Applied (still open; an interview or offer shows as a
  pill), Rejected (the employer's rejection arrived by mail), Dismissed
  (by the user or sorted out), Archived (put away from Below).
- Bulk actions next to the filter: **Score all** on Not scored yet;
  **Score again** (after a profile change) on Matches and Below, only for
  the jobs of that tab; **Apply to all** on Matches and **Archive all** on
  Below, after a confirmation.
- Sorting by score or date, search, keyboard shortcuts (j/k to move, Enter
  for details).
- A click opens a side panel: the listing, the score and why, the timeline
  of all steps, and a quick preview of the cover letter and CV of every run.
  **Doesn't fit** (in the row and in the panel) asks for reasons (quick
  chips like "Too far" or "Agency", or free text), hides the job and stops
  its work. The reasons are stored as a rating, like the swipes in the
  setup: the profile review learns from them and suggests rules on the
  Ideas page. **Reopen** takes the rating back.
- In the side panel of a scored job: **Apply with Questr** (fill in and
  submit) and **Fill in only** (the user submits). Each asks for a short
  confirmation: that click approves the package. Cover letter and CV are
  written first if the job has none. While it runs, **Watch in the
  browser** opens the live view. The results of all attempts are listed
  under "Applications".

## Assistant

**Chats** opens the list of earlier chats, used last first, named by their
first message. A click opens one; writing in it continues that chat. Chats
can be deleted (profile changes they made stay). **New chat** starts an
empty one.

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
  open on the card. When the places in the plan change, learned sites whose
  recipe holds the old place (coordinates or an id instead of a city
  parameter) are learned again on their own; the card says why. While a search runs, a spinning gear appears beside its
  live status.
- **Email**: the user's mailbox. Not connected yet: the address (the
  profile's email is suggested) and **Find settings**, which shows what
  Questr found (the provider and its servers, **Change** to edit them by
  hand), a hint when the provider needs an app password or IMAP turned
  on, or why the address cannot be connected (Microsoft, a forwarding
  address). Then the password and **Connect**, which tests reading and
  sending. Connected: the address and provider, an on/off switch,
  **Change** (the same form; the password can stay empty to keep it) and
  **Disconnect**, the last inbox check ("3 emails, 1 needs you") with its
  log, **Check now**, how often to check, and the latest mails with their
  job (each can be opened to read it). Mail that needs the user is on
  Needs you (Suggest a reply, Read the mail, I'll do
  it myself, Already done); a job shows
  its mail and the employer's answer (Rejected, Interview, Offer), also as
  a pill in the job list. When the mailbox is not the profile's email,
  the card says so and what to do; the Assistant mentions it once per
  chat too.
- **Add a source** by its address. Known sites (Bundesagentur für Arbeit,
  StepStone, Arbeitnow, Workable, FreeHire, Berlin Startup Jobs,
  Himalayas, the web search, LinkedIn, XING, Indeed, job alerts by email)
  are offered with one click.
- **Find more job sites**: **Find sites** has an agent look for job
  boards that fit the user and check them. Its suggestions are listed
  with the reason ("Rust and embedded jobs in Germany; 12 current
  postings") and **Add** or dismiss; the last search and its log are
  shown above them.
- **Sorting new jobs**: the triage runs with their result ("14 kept, 26
  skipped") and their logs.
- **Search now** in the header searches all sources at once.
- **Job alerts by email** is not a card of its own but a switch in the
  **Email** card ("Also read job alerts"): it is the same mailbox and the
  same check. On, each inbox check also reads the job alerts from
  LinkedIn, Indeed, StepStone, XING, Glassdoor and others; the switch
  shows the last result ("12 jobs from 3 alert emails, 4 new, 2 kept") and
  what to set up: the alerts on those sites, sent to the connected
  mailbox, and a LinkedIn/XING login on the Browser page. The switch shows
  only while mail is on. Every source's last search shows how many of its
  new jobs triage kept, once triage is done.
- LinkedIn and XING are presets read by an agent in the browser. A source
  that could not be learned offers **Search in the browser**. A browser
  source that needs a login says so, with a **Log in** button that opens
  the Browser page.

## Documents

There is no separate documents page. Cover letters and CVs show where they
belong: in the job panel (all runs, newest first), in the worker view, and
in the approval items. A click shows the PDF at once. The master CV is in
the profile.

## Assistant

The chat assistant from the architecture page. It is a general assistant,
not only for setup. It can be opened as a side panel from any job or
document, with that item as context.

## Setup

A guided page in four steps, with a stepper on top and a chat of its own on
the right. The page shows every result itself; the agent in the chat does
the work that needs judgment and answers in a sentence or two.

1. **Profile & search:** drop a CV (the agent fills in the profile), what
   you look for in your own words, the search plan (the agent can build it
   from the profile), and a switch per site. While no site is on, the
   card offers the first known sites with one-click **Add** buttons.
   The step counts as done only when the profile has a CV, the plan has
   search terms and a job site is on (`SetupView.missing`).
2. **Rate jobs:** one job card at a time (title, company, place, score,
   pros and cons, source). Swipe or press → (would apply), ← (would not), ↑
   (not sure); Z takes the last one back. After a rating, optional reason
   chips ("Too far", "Agency"). A disliked job is dismissed, as with
   Dismiss. "Learn" has the agent turn the ratings, the reasons and past
   applications into short rules ("You want: React or TypeScript", "You
   avoid: Recruitment agencies"). The rules are stored in the profile's
   preferences, below a fixed heading, so scoring uses them; each change can
   be undone, and the user can remove or add rules by hand.
3. **CV & letter:** pick a liked job; Questr writes a sample CV and cover
   letter, shown as PDFs. "Looks good", or feedback chips ("Too formal",
   "Too long") and a note: the agent updates the writing style when the
   wish holds for every application, and writes that document again.
4. **Done:** what Questr needs (CV, search terms, a site); while one is
   missing the page says "Not ready yet", offers **Back to Profile &
   search** and has no Finish button (the API refuses `finished: true`
   too). When ready: what makes results better (learned rules, approved
   writing), then the optional extras (a mailbox; logins for
   sites searched with the user's account, when such a source is on) with
   links to where they are set up, and a short "How you use Questr from now
   on" (Needs you, Jobs, Activity, Assistant). Finishing resumes Questr if
   it was paused.

The start page opens the setup until it is finished. Settings links to it,
to run it again.

## Ideas

Questr as a career coach. Now and then it reviews the profile, the search
and what the user did (ratings, applied and dismissed jobs), and suggests
what would make applications stronger.

- **Where you stand:** a sentence or two, and a grade from 1 to 5 for each
  area: CV, what you look for, search, writing style.
- **Idea cards,** most important first: what to do, why (with the
  evidence), and either a change Questr can make (shown as before and
  after, or as search terms to add and take out) or a question for the
  user. A search-term idea shows what each term finds right now on the
  sources: postings, how many are new, how many only this term finds, and
  a few example postings with links. An idea about an extra document above
  2 MB shows the original and the smaller copy Questr made, with sizes,
  both to open; the folded row has no one-click Apply for it, so the user
  looks at the copy first.
  - **Apply** / **Add to search** / **Change search** / **Use the smaller copy** makes the change; it can be undone under
    "Recently".
  - **Send answer** (for a question) or **Discuss** opens the Assistant
    with the idea as context; it puts the answer into the profile.
  - **Not for me** dismisses it; Questr does not suggest it again.
- **Go through them** opens the improvement wizard (`/ideas/improve`, also
  "Improve with the Assistant" on the Profile page): the open ideas one at
  a time, most important first, with a progress bar. Each step offers
  **Apply**, **Send answer**, **Skip** or **Not for me**. All answers go to
  one Assistant chat, which works in the background; the last step lists
  what happened and the profile changes the Assistant made, each with
  **Undo**. Without open ideas, the wizard offers to start a review.
- **Review now** starts a review. Questr also starts one on its own after
  the setup: when the profile or the search changed, or after several new
  ratings (at most once a day), and once a week.

Setup is for the first run; after it, the Assistant and Ideas keep the
profile good.

## Profile and Settings

- **Profile:** CV, experience, skills, job preferences, rules, writing style,
  extra documents (references, certificates, transcripts as PDFs, added to
  every application that can take them; a file above 2 MB gets a smaller
  copy made with Ghostscript, which the user opens and approves with "Use
  it" before forms with a 2 MB limit get it), signature (drawn once with mouse,
  pen or finger; it goes on cover letters and German CVs), saved answers. "Improve with the Assistant" opens the improvement wizard.
- **Settings** save by themselves shortly after each change (no Save
  button; the header says "Saving…", "Saved" or "Not saved" with the
  reason). Automation (Applying: On click or Prepare; Questr never
  applies by itself; replies to employers always wait for the user), a link to the setup, workers and browser slots (with the
  recommended values), schedules and backups.

## Logs

Warnings and errors from the backend, the agents and the web page itself,
newest first, so a problem is found without `docker logs`. Filters
**Problems** / **Everything**, a text filter, details per line with
**Copy**, **Copy shown**, **Download** and **Clear**. A page that crashes
shows a card with **Reload** and **Open the log** in place of a blank
screen. See [Troubleshooting](../README.md#troubleshooting) in the README.
