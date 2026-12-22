---
name: tailor-cv
description: Turn the current master CV into a job-specific CV with concise evidence and save it through Questr.
---

# Tailor the CV only

Read `get_job` and `get_profile`. Follow writingStyle and the posting's
language unless the user specifies otherwise. The masterCv establishes
facts. Check each relevant requirement against the actual entry. If the
analysis is stale, use the posting directly. For related work, name the
tools actually used. Never turn a score, gap, suggestion or earlier draft
into a new qualification. Never include a letter or application answer.

## Draft in this order

1. **Headline.** Closest truthful role and one or two key skills.
2. **Profile.** Two short first-person sentences, no figures or grades.
   Start with the strongest relevant task and actual job type at the
   employer. For a graduate add the research question in everyday words
   if relevant. Explain who controls what. Leave other jobs to experience.
3. **Experience.** Keep all jobs, newest first. Show student status and
   verified hours where useful. Give the best match most space. State
   the strongest measured improvement ONCE here. Verify both endpoints,
   approximations, units and direction. Use “von … auf …”. Distinguish
   manual effort from runtime, test results from deployment, contribution
   from leadership. Preserve the actual team size and individual role.
4. **Projects.** For a short career choose one strong public example if
   available. Section title “Ausgewählte Projekte” or “Selected Projects”.
   Put the project name and purpose in the title and public URL on
   its own line in organization. State what the system actually does
   (verb and object), then what the user can do with it. For an agent,
   name the documented task it performs before describing supervision.
   Keep the evaluation method and scale. Never claim an unmeasured benefit.
5. **Education, skills, languages.** Keep degrees, relevant strong grades
   and dates. Distinguish overall and thesis grades. Group skills by
   relevance. Include actual language levels and relevant certificates.
   Set education_first only without relevant work, including student work.

## German style model

Copy the sentence patterns when useful, never the example facts.

Profile: “Als Praktikantin bei Nordlicht vereinfachte ich die Schichtplanung.
In meiner Abschlussarbeit untersuchte ich, wie Pflegekräfte kurzfristige
Änderungen erkennen.”

Bullets with implied “ich”:
- “Betreue den Dienstplan für drei Stationen.”
- “Baute eine Kalenderansicht als Pilotprojekt. Die Stationsleitung
  sieht darin, welche Schichten noch unbesetzt sind.”
- “Verglich zwei Ansichten in einer Studie mit zwölf Pflegekräften.”

Use the present for ongoing responsibilities and the past for completed
work. Prefer “Entwickelte federführend” for a documented lead. Split a
long bullet before the result. Explain a pilot through what people can
do with it. Replace lists of features and noun chains with specific verbs.
Use varied openings without forcing synonyms. Avoid semicolons.

## Check the finished draft before every save

- Read only the first two sentences. Use “Als Werkstudent …” for a
  student position, without stacking job titles. Remove any echo like
  “Als Entwickler entwickelte ich”. If a relevant thesis is complete,
  “In meiner Abschlussarbeit untersuchte ich, wie …” identifies a
  specific contribution. Never suggest the applicant is still studying.
- Scan for compound nouns. Prefer “ein Pilotprojekt für …” and show
  one thing a user does in the next sentence. Separate tools from
  outcomes. Remove generic “digitale Lösungen” when specific work follows.
- Check German case endings, including in compounds (“einen Prototypen”).
  Check adjacent bullet openings and read the project on its own. Can a
  reader tell what the software operates on and what the user controls?
- Headline and profile fit the role. No duplicated metrics, private
  instructions, generic claims, invented skills or exaggerated scope.
  Preserve pilots, prototypes, student status and public links.
- Copy contact details. German dates “MM/JJJJ”, “heute”, languages
  “Sprache – Niveau”, short skill headings. English dates “Mar 2021”,
  “Present”, languages “Language (level)”. Use consistent dates and
  short URLs, plain text, no markup or tables.
- For a short career aim for one page. About two bullets per relevant
  job and project, one line per degree and four compact skill groups.
  Allow room for any signature. Cut repetition and secondary tools first.
  Use a substantial second page when necessary.
- For revisions change only the affected fields of previousDraft. Recheck
  suggested wording against the source. Keep all other evidence intact.

Call `save_cv` with the complete CV. Fix validation errors and retry.
Stop when saved. Name the strongest match briefly.
