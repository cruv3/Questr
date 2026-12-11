---
name: learn-source
description: Find out how Questr can read a job site by itself, and save that as a recipe that Questr checks.
---

# Learn a job site

The user wants Questr to search a job site. Questr will search it on its
own every few hours, without you, with a **recipe**: the address of one
result page plus where the listings are in the answer. Your job is to find
a recipe that works. Questr runs it when you save it and accepts it only if
it finds listings.

## 1. Look at the site

- `curl -sL --max-time 30 -A "Mozilla/5.0" "<address>"` and read what comes
  back. Note the size: a page of a few KB with an empty `<div id="root">` or
  similar needs JavaScript, and the listings come from an API.
- Run a search on the site in your head: what does the address look like
  for "Softwareentwickler in Dresden"? Many sites put the search in the
  address (`/jobs?q=...&l=...`, `/jobs/<term>/in-<city>`).

## 2. Find the best way in, in this order

1. **A JSON API.** Best by far: stable, complete and small.
   - Look in the HTML and its JavaScript files for `fetch(`, `/api/`,
     `graphql`, `rest.`, `search?` and API keys the web app sends in a
     header (for example `X-API-Key`). Download the JS bundles the page
     loads and `grep` them.
   - Look for embedded data: `__NEXT_DATA__`, `window.__INITIAL_STATE__`,
     `application/ld+json`.
   - A web search for "<site> API" or "<site> jobsuche api" often finds a
     public API and its documentation (for example on GitHub or
     bund.dev).
   - Try the API with curl until you get JSON with listings for a search.
2. **An HTML page** whose listings are plain links in the HTML (server
   rendered). Then the recipe is the results address plus a regular
   expression that matches every listing link and nothing else.
   A site that refuses curl with an "Access Denied" (HTTP 403) or a bot
   check that a normal browser passes by itself (Anubis, Cloudflare's
   "Just a moment") can still have an HTML recipe: Questr reads such pages
   in its own browser. Work out the result address and the listing links
   from what you can see (the home page, links in sitemaps, a web search
   for the site's job addresses) and save the recipe; Questr's answer lists
   the links it saw on the page, so you can fix `linkPattern` from there.
   - **Cards without real links.** Some pages render listing cards whose
     links are `href="#"` (JavaScript opens them), but each card carries
     an id (`<li data-id="996837415">`) and the posting has its own page
     (`/job?id=996837415`). Then use `itemPattern` instead of
     `linkPattern`: a regular expression that matches once per card, with
     named groups, and `fields` built from those groups:
     `"itemPattern": "(?s)<li data-id=\"(?P<id>\\d+)\".*?<h2[^>]*>(?P<title>[^<]+)</h2>"`,
     `"fields": {"url": "/job?id={id}", "title": "{title}", "id": "{id}"}`.
     `url` may be relative to the page and must be the posting's own
     page: not the search page with the card selected
     (`/search?selected={id}`), which often needs JavaScript or shows a
     bot check. Find that address in the card's attributes, the page's
     scripts, a sitemap or a web search for one posting, and open one
     with curl to make sure it shows the posting. Add groups for `company` and
     `location` when the card shows them. Rust regex syntax: no
     look-around; `(?s)` lets `.` match line breaks; keep `.*?` short so a
     match does not run into the next card. Check the pattern on the
     downloaded HTML (for example with `grep -oP` or Python) before you
     save it.
   - A site whose free search works only by a form POST often has
     category or SEO pages with a plain address
     (`/<field>/jobs/<term>`): use those, with `{query}` in the address if
     the term is part of it.
3. Neither works (only with JavaScript and no API, behind a login, a
   captcha a person must solve): call `report_blocked` with what you found,
   and end. Do not try to get around bot checks or logins with curl
   tricks.

## 3. Save the recipe

Call `get_search_plan` for real terms and places, then `save_source_recipe`.

- `url` takes `{query}` (one search term), `{location}` (a city),
  `{radius}` (km) and `{page}`. Parameters left empty are dropped, so a
  remote search simply leaves out the location. A site without search (a
  feed of all postings) has no `{query}`; Questr then filters by title.
- Prefer the newest postings first and a limit to recent ones, if the
  site has such parameters. Leave out filters the user did not ask for.
- `remoteUrl`: only if the site has a filter for remote work (a feed may
  have one too). Otherwise map the site's remote flag to `fields.remote`,
  if it has one.
- Narrow by place whenever the site can: a nationwide feed of thousands of
  postings is a poor recipe when the user searches in one city. If the site
  wants coordinates or an id instead of a city name, put the plan's values
  in the address and say so in `notes` ("coordinates of Dresden");
  Questr has the site learned again when the plan's places change. Use
  `{location}` whenever the site takes a city name.
- JSON: `items` is the dot path to the list (`data.jobs`); each field is a
  template with `{path}` pieces from one item: `"{title}"`,
  `"{company.name}"`, `"{locations.0.city}"`,
  `"https://example.com/job/{id}"`. `url` must give a link to the posting
  page a person can open, not an API address. Fill in `company`,
  `location`, `posted`, `id` and `remote` whenever the item has them, and
  `description` only if the item carries the full text.
- `headers`: only what the site's own web app sends without a login (for
  example a public API key). Never cookies or personal tokens.
- `notes`: one or two sentences for the next person: which API, what the
  parameters do.

Questr answers with the listings it found, or with what went wrong (the
HTTP status, the keys of the answer, links on the page). Fix and save
again; you have 8 checks. When it passes, open one listing link with curl to
see that it shows the posting. Then end with one line: what the recipe uses
and how many listings it found.
