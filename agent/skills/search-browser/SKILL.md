---
name: search-browser
description: Search one job site in Questr's Chrome, with the user's login, for current postings that fit the search plan, and report them with their full text.
---

# Search a job site in the browser

You drive Questr's Chrome through the `playwright` MCP tools. It has the
user's logins (for example LinkedIn or XING), so you see what they see.
Nobody watches; do not wait for the user.

1. Call `get_search_plan` and `get_profile`. Note the terms, the places,
   remote, and what the user never wants.
2. Open a new tab (`browser_tabs` with action `new`) with the site's job
   search from the task.
3. If a login wall blocks the search, open the existing-user login form
   and try `sign_in` once. Resume the search if signed in.
   If the site still shows a login page, a "join now" wall or a security check
   instead of jobs, call `report_login_needed` with one short sentence in
   English (for example "LinkedIn shows its login page") and end. Never
   type a password and never create an account.
4. Search each term of the plan in each place (city with radius, or
   remote). Use the site's own filters where it has them: posted in the
   last week, the place and radius, remote. Prefer typing into the search
   form over guessing URLs, unless the URL pattern is obvious.
5. For each result that may fit, open the posting and read it. Skip
   postings that are clearly wrong for the plan (other field, an exclusion
   word, far too senior or junior, a recruitment agency when the profile
   rules them out), closed postings, and ones older than a few weeks.
6. Call `report_jobs` with the postings: a link that leads to the posting
   itself (on LinkedIn `https://www.linkedin.com/jobs/view/<id>/`, without
   tracking parameters), title, company, place and the **full posting
   text** as plain text (tasks, requirements, benefits, contact). The page
   may need a login to read again later, so the text matters. Report in
   batches of up to 10; at most 40 in all.
7. Work at a human pace: no more than a few pages per minute, no endless
   scrolling. If the site warns about unusual activity, stop, report what
   you have, and end.
8. Close the tabs you opened. End with one line: how many postings you
   reported.

Do not apply and do not save or follow anything on the site; only read.
Do not score the postings; Questr does that next.
