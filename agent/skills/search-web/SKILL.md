---
name: search-web
description: Search the web for current job postings that fit the user's search plan, mostly on companies' own career pages, and report them.
---

# Search the web for postings

Job boards are searched separately. You find what they miss: postings on
companies' own career pages and on smaller sites.

1. Call `get_search_plan` and `get_profile`. Note the terms, the places,
   remote, and what the user never wants.
2. Search the web with several focused queries, for example
   `"Rust Entwickler" Dresden Karriere`, `Backend Engineer Rust remote
   Germany careers`, `<field> companies <city> jobs`. Vary the words; use
   the language of the job market. A handful of good searches beat many
   similar ones.
3. Open promising results with
   `curl -sL --max-time 30 -A "Mozilla/5.0" "<url>"` to check that the
   posting is open and current (no "position filled", not years old) and
   that it fits the plan.
4. Call `report_jobs` with the postings you found: the link to the posting
   itself (not a list of jobs), title, company and place. Skip postings from
   the job boards named in the task, recruitment agencies when the profile
   rules them out, and anything that clearly does not fit. At most 40.
5. If nothing fits, call `report_jobs` with an empty list. End with one line:
   how many postings you reported.

Do not score the postings; Questr does that next.
