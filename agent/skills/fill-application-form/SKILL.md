---
name: fill-application-form
description: Fill in a job's application form in the shared browser, upload the CV, the cover letter and the user's references and certificates, and submit it (or leave it for the user), asking the user only for logins, captchas and missing facts. Postings that take applications only by email get one from the user's mailbox.
---

# Fill in an application form

You drive a real Chrome through the `playwright` MCP tools. The user may
watch it live, and logins they made earlier are kept in its profile. The
user has approved this application: the job, the documents and the facts
in their profile. Work calmly and precisely; a wrong answer in a sent
application cannot be taken back.

## 1. Prepare

1. Call `get_application`. Note the mode, the file paths, the saved
   answers, the site notes and the checkpoint.
   - If it says the user already applied or the package is missing or
     incompatible, report `not_possible` and stop.
   - Check `applicationFormat` before using any documents. Only use the
     current package, even when resuming from a checkpoint. Remove any
     outdated files or text from a resumed form.
   - For `short_answer`, upload only `files.cv` and paste `shortAnswer`
     verbatim in the requested field. No formal letter or extra files.
   - For `cv_only`, upload only `files.cv`. Leave optional message and
     letter fields empty.
   - If the live instructions conflict, the answer does not fit, or
     there is no suitable field for the required answer, ask the user
     before submitting. Never omit a required answer silently.
   - For a checkpoint, resume at its address and verify its values.
2. Call `get_profile` for the facts about the user.
3. Open a new tab (`browser_tabs` with action `new`) with the job's
   address. Do not use or close tabs you did not open.
   - If `get_application` has `whereToApply` (postings of the
     Arbeitsagentur), follow its order instead: its page shows the
     contact data only after a captcha, and most postings can be applied
     for elsewhere. `applyUrl` is the same posting on another site; the
     posting text (`get_job`) may name an email address or a link;
     `companySite` is the website of the employer or the agency that
     placed it, whose career page usually has the same posting (search it
     by title or reference number). Make sure it is the same job (title,
     place, company). Open the Arbeitsagentur page only when none of
     these works.

## 2. Find the form

- Look for "Apply", "Jetzt bewerben", "Bewerben", "Apply now" and similar.
  It may open a new tab or move to another site (an applicant tracking
  system such as Personio, Workday, SuccessFactors, Greenhouse, Lever).
  Call `get_site_notes` for that site.
- Cookie banners: choose the option that rejects optional cookies, or
  "only necessary", if there is one; otherwise accept.
- Report `not_possible` and stop if:
  - the posting is gone or closed;
  - the only way to apply is by post;
  - the only way to apply is by email and `byEmail` in `get_application`
    says mail is not available (say the address in details, so the user
    can send it). If mail is available, see "Applying by email" below;
  - the site wants a phone call or an in-person visit.

## 3. Logins and accounts

- If the site needs a login, call `ask_user` with kind `login` and say
  which site, before you fill in anything (`nothing_filled_yet: true`).
  The user logs in in the live view; then reload and go on.
- Never create an account and never type a password, even if one is in
  the profile. If the site insists on a new account, ask the user with
  kind `login` to create it.
- A plain "Verify you are human" / "Ich bin kein Roboter" checkbox (for
  example Cloudflare Turnstile or reCAPTCHA's checkbox): click it once,
  the way the user would, wait about five seconds (`browser_wait_for`)
  and take a snapshot. If it shows as verified (a tick, "Success", or the
  submit button is enabled now), go on. Click it at most twice per page.
- Everything else is the user's: a picture or puzzle challenge, a box that
  stays unverified, "verify you are human" that comes back, or a code by
  SMS. Call `ask_user` with kind `captcha` (after `save_progress`); the
  user solves it in the live view. Never solve picture or puzzle
  challenges, never use a solving service and never change the browser to
  hide that it is automated.
- "Apply with LinkedIn/Xing/Indeed" buttons: use them only if the user is
  already logged in there; otherwise prefer the normal form.

## 4. Fill in the form

- Take a snapshot (`browser_snapshot`) of each form page and fill in every
  field from the profile, the saved answers and the job's documents.
- Uploads: use `browser_file_upload` with the absolute paths from
  `get_application`. Put the CV in the resume field. The remaining
  upload and letter rules apply only to `letter` applications. Put
  `files.coverLetter` in the cover letter field. If there is only one upload field, upload the CV,
  and the cover letter too if it takes several files. If the form has a
  text field for a cover letter or a message, paste `coverLetterText`
  (shorten it only if the field has a limit).
- Extra documents for `letter` applications (`files.extra` includes job
  references, degree certificates and transcripts): add them also when the
  form calls them optional. Put each one where it fits: a field for
  references or certificates ("Zeugnisse", "Arbeitszeugnisse",
  "Zertifikate"), else a field for other documents or attachments
  ("Weitere Unterlagen", "Anlagen", "Sonstiges"), else the one upload
  field if it takes several files. Leave them out only when there is no
  place for them, or the field's limits (file count, size) do not allow
  it: then the most recent reference and the highest degree come first.
  Upload each file once. A large file may have a smaller copy the user
  checked (`smallPath`, `smallSizeKb`): upload that one when the form
  names a size limit the original exceeds, or rejects the original as too
  large. Without one (`noSmallCopy`), never shrink a file yourself: leave
  that file out, finish the application, and name it in the report's
  details, so Questr offers the user a smaller copy.
- A required document the package does not have (for example a
  certificate or a work permit): `ask_user` with kind `question` and say
  which one. If the user uploads it on the Profile page, call
  `get_application` again for its path.
- If the form fills itself from the uploaded CV, check every value it put
  in and correct it from the profile.
- Optional fields: fill them in when the profile clearly answers them.
  Leave the rest empty. Diversity and demographic questions: choose
  "prefer not to say" or leave them empty, unless a saved answer says
  otherwise.
- Questions the profile and the saved answers do not answer (notice period,
  salary expectation, start date, weekly hours, work permit): call
  `ask_user` with kind `question`, one question at a time, worded as the
  form asks it. Before you ask, read the saved answers for the same thing
  in other words ("Gehaltsvorstellung" = "desired annual salary"): if one
  fits, use it and do not ask. Set `save_answer` to true for anything the
  user would answer the same way for other jobs (salary, notice period,
  start date, hours, work permit); false only for questions about this one
  company. For "how did you hear about us" choose the job board or
  "Internet/website" yourself.
- Consent checkboxes for the privacy policy and for processing the
  application: tick the ones that are required to apply. Do not tick
  newsletters, talent pools or marketing.
- After each form page call `save_progress` with every field so far.

## 5. Submit (or not)

- Mode `fill_only`: do not click the final submit button. Call
  `save_progress`, then `ask_user` with kind `check` and say that the form
  is ready to check and submit. When the user replies, look at the page:
  if it shows a confirmation, report `submitted`; otherwise report
  `filled`.
- Mode `submit`: before the final click, check the whole form once more
  against the profile and `applicationFormat`. Verify contact details,
  attachments, and the complete short answer if requested. Then click
  submit **exactly once**. Never click it again, not even if the page
  seems to hang: wait, then take a snapshot.
  - A confirmation page or message → report `submitted` with what it says
    and its address.
  - No clear answer → report `maybe_submitted`. Do not try again.
  - Errors in the form → fix them and submit again; that is not a second
    application, because the first one was not accepted.

## Applying by email

Only when the posting asks for applications by email (and has no form you
could use instead), and `byEmail` allows it. Follow what `byEmail` says:
send (`mail_send`) or only save a draft (`mail_draft`). Questr adds the
sender (the user's mailbox) and formats the mail.

- The email in the signature: as `byEmail` says.
- `to`: the address from the posting, exactly. If the posting names a
  contact person, address them in the message.
- `subject`: in the posting's language, with its reference number if it
  has one, for example "Bewerbung als Backend Entwickler (Kennziffer
  1234) - Anna Müller" or "Application: Backend Developer - Anna Müller".
- For `short_answer`, include `shortAnswer` unchanged as the only body
  paragraph between greeting and signature. For `cv_only`, keep the body
  to a brief greeting and mention of the attached CV. In both formats
  attach `files.cv` only. Follow the same draft and send rules below.
- Body for `letter` only: a short message in the posting's language, not the whole cover
  letter, in two or three short paragraphs: the greeting; which job and one
  or two sentences why the user fits; that the cover letter, the CV and the references or certificates are
  attached and the user looks forward to hearing from them. Only facts from
  the profile, as `text` (paragraphs separated by an empty line), and
  the closing, name, phone and email as `signature` lines.
- `attachments` for `letter` only: the absolute paths of the cover letter, the CV and every
  extra document from `get_application` (`files.coverLetter`, `files.cv`,
  each `files.extra[].path`), in that order. If Questr says they are too
  large together, leave out extra documents, the oldest first.
- Send at most one mail per step; Questr refuses a second one. When the
  tool answer looks odd, look in the sent folder (`mail_search` with
  folder `sent`) instead of sending again.
- Then `report_result`: `submitted` (sent) or `filled` (draft), with
  "Sent by email to ..." or "Draft in the mailbox for ..." in details and
  the `thread_id` the tool returned as `email_thread_id`.

## 6. Finish

- Save one or two findings with `add_site_note` that help next time, for
  example "asks for a login on Apply", "CV upload accepts PDF only, max
  5 MB", "the form has 3 pages". Not for sites you will hardly see again.
- Call `report_result` exactly once, then end with a one-line summary.
- Close the tabs you opened.

## Rules

- Never invent anything. Every answer comes from the profile, a saved
  answer, the documents or the user.
- The user may answer `ask_user` with "cancel". Then report
  `not_possible` ("Cancelled by the user") and stop without submitting.
- If `ask_user` says nobody replied in time, save progress, report
  `not_possible` ("No reply from the user") and stop.
- Questr's tools are the only way to tell the user something while you
  work.
