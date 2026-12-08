---
name: tailor-cv
description: Tailor the user's master CV to one job and save it.
---

# Tailor a CV

1. Call `get_job` (posting, score and its pros and cons) and `get_profile`
   (the master CV is in `masterCv`).
2. Work out what the posting asks for: the key skills, tools, tasks and
   keywords, in the posting's own words.
3. Build the CV from the master CV, in the language of the posting:
   - Headline: the user's role, close to the job title where it is true.
   - Summary: two to four sentences aimed at this job.
   - Experience: newest first. Keep every job the master CV lists (gaps look
     worse than old jobs), but give the relevant ones more bullets and the
     others one or two. Each bullet starts with a verb and shows a result
     where the master CV has one. Use the posting's terms where they
     describe the same thing truthfully.
   - Education, skills (grouped, most relevant first), languages, and other
     sections (certificates, projects) if the master CV has them and they
     help for this job.
   - Dates as the master CV gives them, in one consistent format.
   - Contact data from the profile.
4. Never add a skill, tool, job, degree or number that the profile does not
   contain. Leaving things out is fine; inventing is not.
5. Call `save_cv`. It should fit on two pages; if Questr replies that it
   has more, cut the least relevant content and save again. Then end with a
   one-line summary.
