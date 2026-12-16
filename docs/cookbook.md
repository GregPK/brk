---
layout: cookbook
title: Home Assistant cookbook
permalink: /cookbook.html
---

These recipes use Home Assistant to report what happened away from your desk.
Each pairs a signal from your home with the webhook payload that ends a
`brk` break. Try one recipe at a time with [condition-only breaks](https://github.com/GregPK/brk#condition-only-breaks).

- [Do a drumming exercise](#do-a-drumming-exercise)
- [Exercise for five minutes](#exercise-for-five-minutes)
- [Step away from the desk](#step-away-from-the-desk)
- [Do the laundry](#do-the-laundry)
- [Go outside](#go-outside)
- [Drink a glass of water](#drink-a-glass-of-water)

## Set up your chatbot prompt

Paste this setup prompt into your chatbot, then paste the prompt for one
recipe below. Have your Home Assistant entity IDs and the `brk` computer’s
LAN address handy.

> Help me connect Home Assistant to brk. Ask for my Home Assistant version,
> the relevant entity IDs and their actual states, and my brk computer’s
> LAN address and port before writing YAML. Draft a `rest_command` and an
> automation for me to review. Send HTTP POST with the exact recipe payload
> as plain text in the body. Explain where to put the YAML and how to test it
> with one manual `brk break`. brk listens during breaks. A matching request
> returns `matched` when the break ends and `progress` for an update. A
> different payload returns `ignored`. Treat an unavailable listener as
> normal outside a break. Keep traffic on my LAN.

Home Assistant needs to reach the computer running `brk`. If it runs on a
different device, bind `brk` to the computer’s LAN address with
`--webhook-bind` and restrict access to your Home Assistant host if possible.
[brk listener options](https://github.com/GregPK/brk#webhook-listener) ·
[Home Assistant RESTful Command](https://www.home-assistant.io/integrations/rest_command/)

## Do a drumming exercise

Use entering the Drums zone as the cue to sit down and play. Configure the
break with `--webhook 'play-drums:Do a drumming exercise'`.

> When my tracker enters the Drums zone, send `play-drums` to `/` once.
> Ask whether my zone is a tracker event or a room presence sensor, and use
> the entry event or the change from unoccupied to occupied that fits.

## Exercise for five minutes

Use occupancy in the Exercise zone as a proxy for time exercising. Configure
the break with `--webhook 'exercise:Exercise for five minutes'`.

> Use my Exercise zone sensor to measure five continuous minutes of
> occupancy. Send `exercise` to `/?progress=20` after the first minute,
> then send 40, 60, 80, and 100 at the following minute marks. Cancel the
> sequence if the zone is vacated or the request fails or returns
> `ignored`. On the next entry, start counting from zero. Send absolute
> percentages so a repeated request won’t count the same minute twice.

## Step away from the desk

Use the Desk zone exit event to end the break once you’ve moved away. Configure
the break with `--webhook 'away:Step away from the desk'`.

> When my tracker leaves the Desk zone, send `away` to `/`. If I use a desk
> occupancy sensor, wait for it to stay clear for a few seconds so a brief
> sensor dropout doesn’t count as leaving.

## Do the laundry

Use motion near the washer as the cue to start a load. Configure the break
with `--webhook 'do-the-laundry:Start a load of laundry'`.

> When my washroom motion sensor goes from clear to detecting motion, send
> `do-the-laundry` to `/`. Use motion as a cue that I’ve reached the washer.
> If I have a washer power sensor, show me how to require a cycle to start
> before sending the same payload.

## Go outside

Use outdoor presence or a camera’s existing person detection event.
Configure the break with `--webhook 'go-outside:Step outside for some fresh air'`.

> Use my outdoor presence sensor or my camera’s person detection event to
> send `go-outside` to `/`. Limit the trigger to my porch or yard if the
> sensor supports zones. Ask which event proves I stepped out in my setup.
> If the event could be a passerby, suggest adding a door sensor or a phone
> confirmation. Use the detection event alone without sending camera images
> to brk.

## Drink a glass of water

Use kitchen motion as the cue to get a glass of water. Configure the break
with `--webhook 'drink-water:Drink a glass of water'`.

> When my kitchen sensor first detects motion, send `drink-water` to `/`.
> Add an optional button or NFC tag by the sink if I want to confirm I drank
> the water before the break ends.
