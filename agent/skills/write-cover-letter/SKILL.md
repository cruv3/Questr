---
name: write-cover-letter
description: Write a one-page cover letter for a job from the user's profile and save it.
---

# Write a cover letter

1. Call `get_job` (posting, company, contact person, score and its pros and
   cons) and `get_profile`.
2. Plan before you write: pick the two or three requirements of the posting
   that matter most, and for each the strongest matching proof from the
   profile (a role, a project, a result with numbers if the profile has
   them).
3. Write the letter in the language of the posting:
   - Subject: the job title as the posting names it, with a reference
     number if there is one.
   - Salutation: the contact person if the posting names one, otherwise the
     usual neutral form of the language ("Dear hiring team," /
     "Sehr geehrte Damen und Herren,").
   - Three or four short paragraphs: why this job and this company (use
     something specific from the posting, not flattery); the proof for the
     key requirements; what the user brings beyond that; a short close with
     availability or start date only if the profile states it.
   - Follow the writing style in the profile. Without one: clear, warm, not
     stiff, no clichés like "I am writing to apply" or "team player".
   - At most about 300 words. It must fit on one page.
4. Sender data comes from the profile (name, email, phone, address, links).
   The recipient is the company, with its address if the posting gives one.
   The date line uses the user's city if known, and today's date written
   the way the language does.
5. Call `save_cover_letter`. If Questr replies that the PDF has more than
   one page, shorten the letter and save it again. Then end with a one-line
   summary.
