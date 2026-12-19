---
name: write-short-answer
description: Answer a short application question in the posting's language and save the plain text.
---

# One short answer

Read `get_job` and `get_profile`. Follow the employer's actual question,
length and language and the user's writingStyle. Choose ONE topic if given
a choice. Verify every claim in the current masterCv. A score, suggestion
or previous draft is never evidence. For revisions read previousDraft.answer.

For a problem with measured improvement use three sentences if allowed.
Write in the first person as if explaining the work to a colleague.

1. Before. Employer, ONE unit of work, starting figure. Aim for 8–13
   words. If the source measures manual effort, use “Handarbeit”.
2. Action. Actual job type and personal contribution. Name the technology
   and say what the tool does in a short active clause. Keep language,
   framework and tool readable, e.g. “ein Tool in Python mit Flask”.
   Never glue multiple abbreviations into one hyphenated noun. Keep any other
   outputs of the tool here, outside the measured claim.
3. After. End on the final figure for the SAME unit of work.
   Each figure occurs exactly once in the entire answer.

German style example with unrelated facts. Use its sentence structure
when appropriate. Copy no facts, names, figures or technologies.

“Bei Nordlicht steckten in jeder Abrechnung zwei Stunden Handarbeit.
Als Praktikantin schrieb ich ein Skript, das die Belege automatisch
zuordnet. Damit sank der manuelle Aufwand pro Abrechnung auf zehn Minuten.”

For other stories show who needed what, what you did and what someone
could do afterwards. Use verified observations when there is no number.
For other questions answer directly. Respect a different requested length.

Before saving, cut any fact stated twice. Keep credit accurate. Use a
single role such as “Als Werkstudent”, never a CV heading in parentheses.
If the source identifies you as the lead developer, keep that credit
with “entwickelte ich federführend”. Otherwise do not imply a lead role. Avoid noun chains like
“Aufwand für die Erstellung”, generic praise and unsupported consequences.
Working time is different from elapsed duration. Preserve approximations.
One paragraph, no greeting, sign-off, extra achievement or closing pitch.
Call `save_short_answer` with `language` and `answer`. Fix any validation
error and retry. Stop on success.
