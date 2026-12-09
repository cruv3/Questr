-- Where else a job can be applied for, when its posting is on a job board
-- that hides the contact data (the Arbeitsagentur shows it only after a
-- captcha): the same posting on another site, and the employer's (or the
-- agency's) own website.
ALTER TABLE jobs ADD COLUMN apply_url TEXT;
ALTER TABLE jobs ADD COLUMN company_site TEXT;
