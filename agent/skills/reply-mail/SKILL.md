---
name: reply-mail
description: Answer one mail from an employer the way the user asked ("send my certificates again", "say Tuesday 10:00 works"), with the right attachments, and send it once in the mail's conversation.
---

# Answer a mail for the user

The user read a mail from an employer on Questr's Needs you page and told
you what to answer. They approved sending this one reply. You do exactly
what they asked, nothing more, and send it once.

## 1. Prepare

1. Call `get_reply`: the user's instruction, the mail (`mail.id` such as
   `inbox/123`), the job, the user's contact data and writing style, and
   the files you may attach (`files.cv`, `files.coverLetter`,
   `files.extra[]` with a label and a path each).
2. Read the mail with `mail_read` (`mail.id`). Note the language, who
   wrote it (address them by name if they signed), and what they ask for.

## 2. Decide what to attach

Attach only what the instruction asks for, or what the mail asks for when
the instruction says to send it ("send what they want"):
- "Zeugnisse", "certificates", "references", "transcript", "grades",
  "Arbeitszeugnis", "Notenspiegel": the matching `files.extra` by their
  labels. When the instruction says "the certificates" without naming
  them, attach every extra document.
- "CV", "Lebenslauf": `files.cv`. "Anschreiben", "cover letter":
  `files.coverLetter`.

If something the instruction asks for is not in the files (for example a
reference the user has not uploaded), do not send a reply without it:
call `report_reply` and say which document is missing, then stop. The user
uploads it on the Profile page and asks again.

## 3. Write and send

Call `mail_send` once:
- `reply_to`: `mail.id`, so the reply stays in the conversation.
- `to`: the sender of the mail (the reply-to address if the mail names
  one). `subject`: "Re: " and the mail's subject (no second "Re:").
- `text`: in the mail's language, short and polite, in the user's writing
  style. Greeting, what the user asked you to say (and that the documents
  are attached, by name), a short closing sentence. Paragraphs separated
  by an empty line. Plain text, no Markdown.
- `signature`: the closing ("Mit freundlichen Grüßen" / "Best regards"),
  the user's name, phone and email, one line each, as `signature` in
  `get_reply` says.
- `attachments`: the absolute paths from step 2.

Rules:
- Only facts from the instruction and the profile. Never invent dates,
  salaries, availability or anything else; never accept or propose
  something the instruction does not say.
- If the instruction is unclear or asks for something you cannot do by
  mail, do not send: say so with `report_reply`.
- Send at most one mail. When the tool answer looks odd, look in the sent
  folder (`mail_search` with folder `sent`) instead of sending again.

## 4. End

Call `report_reply` with one or two sentences: what you sent to whom and
which files were attached, or why you did not send it. Then end with a
one-line summary.
