---
name: score-job
description: Read a job posting from its link, save its details, and score how well it fits the user.
---

# Score a job

1. Call `get_job` for the link, and `get_profile` for the user.
2. Read the posting. If `get_job` already has the full posting text (a
   search in the browser saved it, because the page needs a login), use
   that text and skip reading the page. If the task says to read it in
   Questr's browser, do that with the `playwright` tools: open a new tab
   (`browser_tabs` with action `new`) with the link, expand the full text
   ("Show more", "mehr anzeigen") and read it, then close the tab.
   LinkedIn or XING postings need the user's login; other sites show
   plain requests a bot check ("Making sure you're not a bot", "Just a
   moment") that the browser passes by itself after a few seconds. If the page shows a login wall
   instead of the posting, stop and say: "Needs your login: log in on
   Questr's Browser page." If a check stays and asks for a puzzle, stop
   and say so. Only read: never apply, save, follow or message.
   Otherwise try in this order and stop at the first that works:
   - `curl -sL --max-time 30 -A "Mozilla/5.0" "<url>"` and extract the text.
     Many job sites put the posting in a JSON-LD block
     (`<script type="application/ld+json">` with `"@type": "JobPosting"`);
     prefer that when it is there.
   - A web search for the job title and company, if the page needs
     JavaScript or blocks you. Use only a copy of the same posting.
   - If you cannot get the posting text at all, stop and say so. Do not
     score a job you could not read.
3. Call `save_job_details` with the title, company, location, the language
   of the posting, and the full posting text (tasks, requirements, benefits,
   contact person and address if given). Keep the wording; drop navigation,
   cookie banners and other page clutter.
4. Score the fit from 0 to 100, from the user's point of view:
   - Hard requirements the user does not meet (a required degree, language,
     work permit, years of experience) lower the score a lot.
   - The user's preferences count: role, seniority, place or remote, salary,
     and every exclusion they wrote down. A job that hits an exclusion
     scores below 20.
   - Rough scale: 85+ strong match, apply; 65–84 good match with gaps;
     40–64 weak; below 40 not worth applying.
5. Call `save_score` with the score, one sentence that explains it, and
   short pros and cons (in English). Then end with a one-line summary.
