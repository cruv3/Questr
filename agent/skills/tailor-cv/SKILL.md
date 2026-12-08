---
name: tailor-cv
description: Tailor the user's master CV to one job and save it.
---

# Tailor a CV

A reader skims a CV in seconds: the headline, the summary, the first
bullets of the newest job. Those must answer "can this person do our job?"

## 1. Gather

1. Call `get_job` (posting, score and its pros and cons) and `get_profile`
   (the master CV is in `masterCv`).
2. Work out what the posting asks for: the key skills, tools, tasks and
   keywords, in the posting's own words. Note the three that matter most.

## 2. Build the CV

From the master CV, in the language of the posting:

- **Headline:** the user's role, close to the job title where it is true,
  with two or three core skills: "Softwareentwickler | C#/.NET, APIs und
  KI-Integration".
- **Summary:** two to four sentences: who the user is (role and field),
  how much experience in what, the strongest result or strength, and what
  they bring to this job. A positioning statement, not a list of traits:
  no "motivated", "passionate", "team player". State facts confidently,
  without weakening words ("knapp", "nur", "erste"; "only", "some").
  Round durations simply ("fast vier Jahre", "über drei Jahre"; "nearly
  four years"), never "drei Jahre und zehn Monate". Job type and hours per
  week belong in the experience entry, not in the summary.
- **Experience:** newest first. Keep every job the master CV lists (gaps
  look worse than old jobs), but give the relevant ones more bullets (three
  to five) and the others one or two.
- **Bullets:** each shows what the user did and what came of it:
  situation or problem, action, result. "Entwickelte ein WPF-Werkzeug für
  Kunden-Patches; reduzierte den Aufwand pro Patch von sechs Stunden auf
  20 Minuten." Aim for a measurable result (time, volume, percentage, team
  size, users) in more than half of them, but only numbers the master CV
  has. Start with a strong verb (entwickelte, baute, automatisierte,
  führte ein, senkte; built, led, automated, reduced). Never start with
  "Verantwortlich für", "Mitarbeit bei", "Unterstützung bei",
  "Responsible for", "Helped with", "Involved in": they describe being
  near the work, not doing it. One or two lines each.
- **Keywords:** use the posting's terms where they describe the same thing
  truthfully, in context (in the summary and bullets), not as a stuffed
  list. Name a tool the way the posting does ("Azure DevOps", not "ADO").
- **Projects:** if the master CV has projects that prove a key requirement,
  include them in a section titled "Ausgewählte Projekte" / "Selected
  Projects".
- **Education, skills** (grouped, the groups and items most relevant to
  the job first), **languages**, and other sections (certificates) if the
  master CV has them and they help for this job.
- **Career starters:** set `education_first` to true only when the user
  has no relevant work experience: nothing but short internships, or jobs
  unrelated to the target role. Working student jobs ("Werkstudent") and
  freelance work in the field are real experience: with them, leave it
  false, also for a fresh graduate.
- Dates as the master CV gives them, in one consistent format. Contact data
  from the profile.

## 3. Language conventions

Questr lays out the page (German: a label column on the left, the content
on the right; English: one column that applicant tracking systems read
well) and sets the order: experience, projects, education, skills,
languages, other sections (education first with `education_first`). A
section whose title contains "Projekt" or "Project" goes right after the
experience. You supply the text.

- German ("Lebenslauf"): dates "MM/JJJJ", a current job ends with "heute".
  Bullets in the past tense for past jobs, in the present for the current
  one. Each language as "Sprache – Niveau", for example "Englisch –
  verhandlungssicher (C1)" or "Deutsch – Muttersprache": the language goes
  in the left column. Skill group names are short (one or two words; they
  sit in the narrow left column). Questr adds place and date at the end.
- English: dates "Mar 2021" or "03/2021", one style throughout; a current
  job ends with "Present". Spelling (US or UK) as in the posting. Never a
  photo, date of birth, marital status or nationality.
- Both: standard section titles (Questr sets the main ones), no Markdown,
  no tables inside text, links as short forms ("github.com/name"). Spell
  out an uncommon abbreviation once.

## 4. Check before saving

1. **Facts:** never add a skill, tool, job, degree or number that the
   profile does not contain, and never attach a result to a different job
   than the master CV does. Leaving things out is fine; inventing is not.
2. **Skim test:** do the headline, the summary and the first two bullets of
   the newest job show the three key requirements from step 1.2? If not,
   reorder or reword.
3. **Tense and verbs:** past jobs in the past tense, the current one in the
   present; no bullet starts with a weak opener from the list above.

## 5. Save

Call `save_cv`. Length: one full page, or two pages when the experience
needs them (about ten years or more), never more. Questr replies with the
page count and tells you when the last page is nearly empty or there are
too many; then cut the least relevant content and save again. Then end
with a one-line summary.
