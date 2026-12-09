---
name: find-sources
description: Look for job sites that fit the user's field, places and languages, check that they list fitting jobs, and suggest the best as new sources.
---

# Find new job sites

Questr already searches some job sites. You look for more that are worth
it for this user and suggest them. The user decides; you add nothing.

1. Call `get_profile`. Note the field and role, the seniority, the places
   (the search plan in the task) or remote, the languages, and what the
   user never wants.
2. Search the web for job boards where such jobs are posted, for example:
   - boards for the field or the technology ("Rust jobs Germany",
     "Embedded Jobbörse", "IT-Jobs Bayern"),
   - boards of the region or city,
   - boards for remote work open to people in the user's country,
   - associations, institutes or industries that run their own job board.
   Leave out the sites in the task's list, general search engines,
   recruitment agencies' own sites, single companies' career pages, sites
   that sell CVs or charge applicants, and sites that only copy other
   boards' postings.
3. Check each candidate before you suggest it: open its job search for a
   term of the plan (`curl -sL --max-time 20 -A "Mozilla/5.0" "<url>"`,
   or a web search for `site:<host> <term>`). It counts when it shows
   current postings that fit the plan, posted in the last weeks. Skip a
   site that shows none, only old ones, or wants a paid account to see
   them. A site that needs a login or JavaScript is fine; say so in the
   reason.
4. Call `suggest_sources` once, best first, at most 8: the name, the
   address of its job search (https), and one short sentence in English
   on why it fits and what you saw ("Rust and embedded jobs in Germany;
   12 current postings for 'Rust'", "Needs a login to see postings").
   Fewer good sites are better than many weak ones. If none is worth it,
   call it with an empty list.

End with a one-line summary.
