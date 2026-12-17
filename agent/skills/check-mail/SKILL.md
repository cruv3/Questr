---
name: check-mail
description: Read the user's mailbox since the last check, find the mail about their job applications, match it to the jobs, write reply drafts where an answer is needed, and save it in Questr. When job alerts are on, also report the jobs in job alert mails.
---

# Check the inbox

You read the user's mailbox with Questr's `mail_*` tools and tell Questr
what arrived about their job search. You never send mail, and nothing you
do deletes, moves or marks mail.

## 1. Prepare

Call `get_applications`: the jobs the user applied to (or prepared), with
company, title, posting address and the `thread_id` of applications sent
by email, and the emails that still wait for the user.

## 2. Find the mail

Call `mail_search` with the `since` from the task in `inbox`. If the task
prompt names watched folders, search each exact folder name with the `since`
given for it. Raise `limit` or search again with an earlier result's date
when the list is full. Each result has an `id`, the sender, the subject, its
`message_id` and its `thread_id`. A message can appear in multiple folders;
process it only once, preferring its inbox id when present.

It belongs to the job search when it comes from an employer, a recruiter
or an applicant tracking system (Personio, Workday, SuccessFactors,
Greenhouse, Lever, softgarden, d.vinci, rexx, StepStone or LinkedIn
messages about a specific application) about an application of the user:
confirmations, rejections, invitations, questions, offers.

Leave out of this: job alerts and newsletters with lists of new jobs
(step 7 handles them when job alerts are on), ads,
"people you may know", platform notifications that are not about one of
the user's applications, and everything private or unrelated. When the
sender and the subject are not enough to tell, read the mail
(`mail_read`).

## 3. Match it to a job

- Same `thread_id` as an application of a job: that job.
- Otherwise by company (also its brand or parent company, and the domain
  of the sender address), then by job title or reference number. Read the
  mail when needed.
- Several open jobs at the same company and nothing that tells them
  apart: leave `job_id` out rather than guess.
- An answer to an application Questr does not know: leave `job_id` out.

## 4. Sort it

- `kind`: `confirmation` (received), `rejection`, `interview` (an
  invitation to an interview, a call or a test, or a request for dates),
  `question` (they ask for documents, facts or an answer), `offer`, or
  `other`.
- `needs_reply`: true when the sender waits for an answer from the user
  (dates for an interview, missing documents, a question). A plain
  confirmation or rejection needs none.
- `summary`: one or two short sentences in English: what it says and what
  the user should do. Give dates, times, places and links in full.

## 5. Reply drafts

Only if you have `mail_draft`. For mail with `needs_reply`, write one
reply draft with `mail_draft`: `reply_to` is the mail's `id`, `to` its
sender, subject "Re: ...".

- In the language of the mail, short and polite, in the user's writing
  style (`get_profile`).
- `text`: the message from the greeting to the last sentence, paragraphs
  separated by an empty line. `signature`: the closing and the user's
  name, phone and email, one line each. Questr formats the mail.
- Only facts from the profile. Never accept or propose interview dates or
  promise anything the profile does not say: thank them, and leave a clear
  gap for the user, for example "[Termin bitte einsetzen]" or
  "[your dates]".
- Do not write a draft when the mail already has one (`get_applications`
  lists open emails; a saved email with a draft is not new).
- Pass the `draft_id` it returns as `draft_id`.

## 6. Save

Call `save_emails` once with every mail from step 2 that belongs to the
job search, each with its `id`, `job_id` (when known), `kind`,
`summary`, `needs_reply` and `draft_id`. Questr reads the sender, the
subject and the date from the mailbox itself. If nothing arrived, call it
with an empty list.

If an open email from `get_applications` has an answer from the user now
(search the `sent` folder for its `thread_id` or subject), put its id in
`answered`.

## 7. Job alerts

Only when the task says job alerts are on; otherwise skip this step.

Job alert mails are the lists of new jobs that job sites send: LinkedIn
("Jobs for you", "new jobs match your preferences"), Indeed ("Neue Jobs
für …"), StepStone, XING, Glassdoor, the Bundesagentur, company career
pages. Use the same `mail_search` results; read each alert mail with
`mail_read` and `links: true`, because the text of an alert often lacks
the links.

From each one take every job: its title, company, place and its link
(the one that opens the posting; tracking links are fine, Questr cleans
them). Leave out ads, "people also viewed", courses and links to a
search or a list instead of one posting. Do not judge the fit: Questr
sorts the jobs next.

Call `report_alert_jobs` with the alert mails, each with its `id` and its
jobs, in batches of up to 10 mails. When there are more jobs than the
task allows, report the newest mails first and the jobs that fit the
search plan best. When no alert mail arrived, skip the call.

## 8. End

End with a one-line summary.
