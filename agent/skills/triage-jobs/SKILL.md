---
name: triage-jobs
description: Sort new job listings quickly into "worth scoring" and "skip", from title, company, place and the start of the text.
---

# Sort new listings

Questr's job search found new listings. Scoring one properly costs time
and money, so you decide first which are worth it. Be quick: do not open
links and do not search the web.

1. Call `get_profile` and `get_listings`.
2. For every listing decide:
   - **keep** when it could fit: the role matches what the user does or
     wants, the place or remote fits, and nothing rules it out.
   - **skip** when it clearly does not fit: another profession, far too
     junior or senior, a place the user cannot work in, something the
     user's preferences exclude (for example temporary employment agencies
     if they say so), an internship or student job they did not ask for.
   - `remote: true` often only means some home office is possible: the
     job is still hybrid at its location. Judge the place by the location
     too, and skip a listing whose location is beyond the user's distance
     limits unless its title or text says the job is fully remote.
   - When in doubt, keep. A wrong skip loses a good job; a wrong keep only
     costs one score.
3. Call `save_triage` with a decision and a reason of a few words for
   every listing (in English). Then end with one line: how many you kept.
