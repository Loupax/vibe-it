# Decisions

## 2026-11-29: first step

User: "write a script that downloads those emails and stores them in my ~/.cache
folder raw. I can later put it in a cron job, but don't bother with that yet."

- Name: Aide, chosen by the user ("I like Aide").
- Python standard library only.

## 2026-11-29: OAuth instead of an app password

Google offered no app password for the account, with 2-step verification
already on. User: "lt's do the oauth thing". Gmail API, `gmail.readonly` scope.

## 2026-11-29: processing

User: "for now I'll use you for all use cases. We'll refine once we have
something working." Haiku 5.5 through the Claude API, one request per mail,
signed in with `ant`. Records are plain text files.

## 2026-11-29: dates

User: "if we can't extract datetime from the pictures, fallback on the date the
email got sent. It is safe to assume I took the picture right before I ate or
right after buying stuff".

## 2026-11-29: after comparing Haiku and Sonnet

User: "yes, do all three": groceries on a receipt are not food eaten; short
line-by-line records without payment-terminal filler; Sonnet 5.5 as default.
Haiku had read a quantity line wrongly on a receipt and counted the groceries
as nutrition.

## 2026-11-29: work list and feature requests

User: "mimic the TODO format we already use on web and wire2. I want to be able
to create feature requests using github issues." aide is an active project for
the coordinator; open items wait for the user until requested.
