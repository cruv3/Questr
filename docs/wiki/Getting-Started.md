# Getting Started

This page takes you from nothing to Questr searching and applying for you.
It takes about 20 minutes, most of it rating a few jobs.

## What you need

- A computer that runs Docker (Linux, macOS or Windows with Docker
  Desktop) with about 3 GB of free memory.
- A ChatGPT account with Plus, Pro or a business plan, or an OpenAI API
  key. Questr's agents run on the Codex CLI, which uses that account.
- Your CV, as a PDF or a text file. Without one, Questr can build your
  profile with you in the chat.
- Optional: an email account that offers IMAP and SMTP (Gmail with an app
  password, GMX, Web.de, Posteo, your web host, …). Microsoft mailboxes
  (Outlook, Hotmail) are not supported.

## 1. Start Questr

```bash
git clone <this repository>
cd Questr
docker compose up -d --build
```

The first build takes a few minutes. Then open http://localhost:8080.

If port 8080 is taken, start it on another port:
`QUESTR_HOST_PORT=8096 docker compose up -d`.

Questr keeps all its data (database, documents, the Codex login, the
browser profile) in the `questr-data` Docker volume. Updating is
`git pull` and `docker compose up -d --build`; the data stays.

## 2. The Setup page

Questr opens on **Setup** until you finish it.

**Sign in.** Click **Sign in with ChatGPT**. Questr shows a link and a
code: open the link, sign in to ChatGPT and enter the code. The page
notices the sign-in by itself. If ChatGPT says device codes are turned
off, turn on "device code authorization" in ChatGPT's security settings
and try again. With an API key, click **Use an OpenAI API key instead**.

**Profile & search.** Drop your CV: Questr reads it and fills in your
profile. Say in your own words what you look for ("backend jobs, remote or
near Cologne, no consulting"). Click **Build from my profile** and check
the search terms and places it suggests. Under **Where to search**, add at
least one job site with **Add**: the Bundesagentur für Arbeit, StepStone
and Arbeitnow need no login. More sites are on the **Sources** page.

Questr needs all three (a CV, search terms and a job site) before it can
find jobs. The first step gets its check mark only then, and the setup
cannot be finished without them.

**Rate jobs.** Questr searches and shows found jobs one by one. Swipe
right if you like a job, left if not (and say why with a chip). After five
or more ratings, click **Learn from … ratings** and Questr writes down
rules it uses when it scores new jobs. You can edit or remove each rule.

**CV & letter.** Questr writes a cover letter and a CV for one good job.
Read them and say what to change with the chips or in the chat, until you
approve both.

**Done.** Click **Finish and start Questr**.

## 3. Every day

- **Needs you:** questions from a running application (a fact Questr does
  not know, a login, a captcha), replies from companies, failed runs.
  Look here first.
- **Jobs:** every job Questr found, best matches first. Open a job to see
  why it scored as it did, write the cover letter and CV, or let Questr
  apply: **Apply with Questr** fills in and submits the form,
  **Fill in only** leaves the submit to you. Mark jobs you applied to by
  hand as **Applied**.
- **Activity:** what the agents do right now, with a live log, and what
  they did in the last 24 hours.
- **Assistant:** a chat for anything else ("make my CV shorter",
  "add Python to my skills", "write a reply to this mail").

Questr never sends an application or an email unless you start it.

If something does not work, open **Logs** (a red **new** badge appears there
when a problem comes in). See [Troubleshooting](Troubleshooting.md).

## 4. Optional extras

- **Your mailbox** (Sources page, Email card): Questr then applies by email
  where a posting asks for it, reads replies and marks rejections, and can
  read job alert emails from job sites.
- **LinkedIn, XING, Indeed** (Sources page): these are searched in
  Questr's own browser. For LinkedIn and XING, log in once on the
  **Browser** page.
- **Ideas:** now and then Questr reviews your profile and search and
  suggests improvements.

## Safety

The web UI has no login, and it controls a browser with your logged-in
sessions. Keep it on `localhost` (the default) or a private network such
as a VPN. Never open the port to the internet.
