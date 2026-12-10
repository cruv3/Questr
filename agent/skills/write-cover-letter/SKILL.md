---
name: write-cover-letter
description: Write a one-page cover letter for a job from the user's profile and save it.
---

# Write a cover letter

A reader decides in the first two sentences whether to read on. Polished
but generic letters are everywhere now, and recruiters spot AI-written
ones by their sameness; what gets read is a letter that could only have
been sent to this company, by this person.

Write like a senior recruiter who knows what this hiring manager wants:
which doubts they have about a candidate like the user, and which proof
puts those doubts to rest. The CV shows what the user did; the letter
shows who they are, why this job, and why they will be good at it.

## 1. Gather

1. Call `get_job` (posting, company, contact person, score and its pros and
   cons) and `get_profile`.
2. Research the company, in about five minutes. Search the web, and open
   the company's own pages with
   `curl -sL --max-time 30 -A "Mozilla/5.0" "<url>"`. A page that fails
   (404, empty, blocked) is no reason to stop: start from the home page,
   follow its links, and try the usual pages ("Über uns", "Unternehmen",
   "Referenzen", "Projekte", "News", "Karriere", "Impressum"; "About",
   "Customers", "Blog", "Careers", "Imprint"). Find:
   - **One specific thing** about the company: a product, a customer group,
     a technical problem, a recent launch or piece of news, a project on
     their reference or engineering page. Use it only if it is true,
     current and links to the job. If you find nothing solid, use a
     concrete detail of the posting instead; never invent one.
   - **The contact person:** first the posting ("Ansprechpartner",
     "Kontakt", "Deine/Ihre Ansprechpartnerin", a name with an email or
     phone number), then the careers page. Use a person only if they are
     clearly the contact for applications or for this job, never a guess
     such as the CEO from the imprint.
   - **The address:** from the posting (its contact block, or "Arbeitsort"
     / "Standort" with street and postcode), else the imprint of the
     company's site. In German letters the address field needs street and
     "PLZ Ort" on separate lines; the company name alone looks unfinished.

## 2. Plan before you write

- Who the user is, in one sentence a recruiter remembers: level, field,
  strongest proof ("Master in Medieninformatik mit 1,3, fast vier Jahre
  Softwareentwicklung bei Siemens neben dem Studium, baut in seiner freien
  Zeit KI-Agenten"). The letter must make this clear in its first
  paragraph.
- Their doubt: what would make the hiring manager hesitate about the user
  for this job (a career starter: independence, learning speed, whether
  they stay; someone self-employed: why they want employment now; a career
  changer: the missing years)? Pick the proof that answers it, without
  naming the doubt.
- Their need: the two or three requirements that matter most for this job,
  in the posting's own words.
- Your proof: for each, the strongest matching story from the profile, as
  situation, action, result ("the release process took six hours per patch;
  I built a tool that automated it; now it takes 20 minutes"). Prefer
  results with numbers where the profile has them.
- The hook: the single best pairing of their need and your proof, or the
  company detail from step 1 if it connects to the user directly.

## 3. Write

In the language of the posting. Three or four short paragraphs, at most
about 300 words.

1. **Opening (two or three sentences):** who the user is and the hook:
   their strongest proof for this job, or the company detail and why it
   matters to the user. Never open by restating the posting ("Für Ihre
   Anwendungen suchen Sie …", "Sie suchen jemanden, der …", "For your
   team you are looking for …"): the reader wrote the posting. The
   subject already says that this is an application.
2. **Proof (one or two paragraphs):** the stories from the plan, at most
   one story per paragraph, each tied to a requirement. Tell what the CV
   cannot: the context, the decision, the result. Do not list the CV
   again: never more than two roles or projects in one paragraph.
3. **Why this company:** the specific detail from step 1, and why it
   matters to the user, in two or three sentences. This is the paragraph
   that must not fit any other company; it is not a place for more
   projects. Skip praise that would fit any company.
4. **Close (one or two sentences):** a confident, plain next step. Start
   date or availability only if the profile states it, and salary only if
   the posting asks for it.

Vary the structure between letters: lead with the story that fits this
job best (the thesis for an AI role, the release tool for a .NET role, a
customer project for a consultancy), not always the same one. If the CV
raises an obvious question (self-employed now and applying for a job, a
gap, a change of field) and the profile gives the reason, answer it in one
positive sentence; never invent a reason.

Show some personality: one sentence on what the user enjoys in this kind
of work, anchored in something they did (a project built in their free
time says more about drive than any adjective). A good grade is worth
naming for a career starter.

Voice:

- Follow the writing style in the profile. Without one: clear, warm,
  confident, the way a capable person explains their work to a respected
  colleague.
- Vary sentence length; mix short statements with longer ones. Keep
  sentences under about 25 words. No two sentences in a row start the same
  way.
- Concrete over abstract: a named tool, a number, a result. Each claim has
  proof next to it.
- State facts without shrinking them. Never apologise for missing
  experience; show the closest thing the user has done. Leave out framing
  that makes an achievement smaller and explains nothing (job type, hours
  per week: "als Werkstudent mit 20 Stunden pro Woche"); the CV has it.
  If the profile's writing style asks for it, mention it once, briefly.
- Name the project's purpose before its stack: what it does and for whom,
  then the technology, never a list of projects with their tools.
- German letters always use "Sie", even when the posting says "du".
- Match the tone to the company: startups and tech teams direct and
  conversational, large companies and the public sector more measured.

Never use these (or their equivalents in other languages):

- German: "Hiermit bewerbe ich mich", "mit großem Interesse habe ich Ihre
  Anzeige gelesen", "hochmotiviert", "Teamplayer", "belastbar",
  "Leidenschaft", "spannende Herausforderung", "spricht mich besonders
  an", "reizt mich", "bringe ich mit:", "ich würde mich freuen" (write
  "ich freue mich"), "obwohl ich noch wenig Erfahrung habe".
- English: "I am writing to apply / express my interest", "I am excited
  about the opportunity", "passionate", "team player", "aligns perfectly
  with", "I believe I would be a great fit", "Despite my limited
  experience".
- Phrases that mark a letter as machine-written, because every such letter
  uses them: "Diese Verbindung aus … und …", "verbindet für mich …",
  "passt zu meiner Erfahrung", "passt zu meinem Interesse an",
  "an dieser Verbindung möchte ich mitarbeiten", "praxisnah",
  "konkreter Nutzen im Alltag"; "This combination of … and …", "aligns
  with my experience", "resonates with me". Say the concrete thing
  instead: what the user wants to do there and why.
- A slogan with a colon as the opening ("Softwareentwicklung und
  Automatisierung verbinden: …"). Start with a full sentence about their
  need or the user's result.
- Long dashes as a stylistic tic. In German the dash "–" is normal in
  ranges and the subject; in running text use at most one.

## 4. Check before saving

Go through the letter sentence by sentence:

1. **The 50-company test:** could this letter go to 50 other companies with
   only the name changed? Then the opening or the company paragraph is too
   generic; rewrite it.
2. **The recruiter test:** after the first paragraph, does the reader
   know who the user is and why they should keep reading? After the
   letter, would they remember one concrete thing about the user? If not,
   sharpen the opening and the proof.
3. **Facts:** every number, tool and result belongs to the job or project
   it is attributed to in the profile. Never combine results from two
   employers in one sentence. Nothing is longer, bigger or more senior than
   the profile says.
4. **Tense:** present tense only for a job without an end date; past tense
   for everything else.
5. **Framing:** search the letter for "Werkstudent", "Praktikum",
   "Stunden pro Woche", "Teilzeit" ("working student", "intern", "hours a
   week", "part-time"). Remove each one unless the sentence needs it to
   make sense; say "bei Siemens" instead of "als Werkstudent bei Siemens".
   The user's writing style in the profile comes first: if it asks to
   name the job type or hours, name them once, briefly, as context and not
   as a limit: "neben dem Studium bei Siemens", not "als Werkstudent mit
   20 Stunden pro Woche".
6. **Form:** in German "Sie" throughout; the recipient has a street and
   "PLZ Ort" if one exists anywhere you looked; the salutation matches the
   contact person.
7. **Sound:** read each sentence as if aloud. Rewrite anything stiff,
   anything with business jargon, and anything from the list above.

## 5. Form and save

Sender data comes from the profile (name, email, phone, address, links).
The recipient is the company, with its address if the posting gives one.
Questr lays out the page (German letters per DIN 5008); you only supply the
text. Follow the conventions of the letter's language exactly:

- German:
  - `date_line`: the user's city and the date, "Amberg, 8. Dezember 2026".
  - `subject`: no word "Betreff", for example "Bewerbung als
    Softwareentwickler (m/w/d) – Referenz-Nr. 12345".
  - `recipient`: `company`, `contact` as "Frau Dr. Anna Schmidt" (or the
    full name without "Frau"/"Herr" if you cannot tell), and `address` as
    two lines: street, then "PLZ Ort".
  - `salutation`: "Sehr geehrte Frau Schmidt," / "Sehr geehrter Herr
    Schmidt," for a contact person, with a title such as "Dr." if they
    have one; "Guten Tag Kim Schmidt," if you cannot tell the form of
    address; otherwise "Sehr geehrte Damen und Herren,". It ends with a
    comma, so the first paragraph starts with a lowercase letter (unless
    it starts with a noun or a name).
  - `closing` has no comma: "Mit freundlichen Grüßen".
- English:
  - `date_line`: the date only, "8 December 2026" (no city).
  - `subject`: "Application: Software Developer (ref. 12345)".
  - `salutation`: "Dear Ms Smith," or "Dear Hiring Team,". Avoid "Dear Sir
    or Madam" and "To whom it may concern".
  - `closing` ends with a comma: "Kind regards," (or "Yours sincerely,"
    after a named salutation).
- Other languages: their usual business-letter forms.
- Never put line breaks, the sender's name or a signature into the
  paragraphs or the closing; Questr adds the name below the closing, with
  the user's handwritten signature when they have one.

Call `save_cover_letter`. If Questr replies that the PDF has more than one
page, shorten the letter and save it again. Then end with one line: the
hook you chose, the company detail you used, and where the contact person
and address came from (or that you found none).
