# Screen Blocker

A tray app for Windows (and macOS) that forces screen breaks. It counts real
screen time, warns you, then covers every monitor until the break is over and
you click **Start**. The next focus block counts from that click.

No account, no network except an optional calendar feed, no installer: one exe
and a `config.toml` beside it.

## One cycle

| Step | What happens | Setting |
|---|---|---|
| Focus | Screen time is counted. Idle, locked and sleeping time is not, and pays screen time back. | `work_minutes` |
| Warning | Corner badge at 5, 3 and 1 min, then a seconds countdown. One "+5 min" snooze. | `warn_at_minutes`, `snooze_minutes` |
| Break | Every monitor is covered; keys are swallowed. 1 min of rest per 5 min on screen. | `rest_ratio`, `rest_min_minutes`, `rest_max_minutes` |
| Start | The cover stays up, showing **Ready**, until you click Start or press Enter. | `wait_for_start` |

Other rules:

- A break waits while a call (microphone or camera in use), a presentation or a
  calendar event is running, and is pulled forward when it would collide with one.
- After 150 min on screen without a long rest, the next break is 25 min.
- The break screen shows an emergency code. Typing it ends the break; the break
  returns 10 min later. Two per day.
- Tray menu: Break now, Pause, Settings, Evidence behind the rules, Log,
  Start with Windows, Quit.

## Why it works

Your brain slows down after 20 to 45 minutes of focused work, you do not notice
it, and a real break fixes it without costing output. The details:

- **You slow down before you feel tired.** After 20 minutes of unbroken
  attention people react slower, some by up to 30 %. How tired they felt said
  nothing about how much they had slowed. That is why the clock decides, not you.
  [Lim 2010](https://doi.org/10.1016/j.neuroimage.2009.11.020)
- **After 45 minutes the focus areas start to idle.** Brain recordings show
  sleep-like activity in the areas that handle focus and self-control, in people
  who are awake and say they feel fine.
  [Ordali 2024](https://doi.org/10.1073/pnas.2404213121)
- **Breaks do not cost output.** Office staff given an extra 5-minute break
  every hour typed faster and got the same amount done with 20 minutes less time
  at the desk, and with less eye strain.
  [Galinsky 2007](https://doi.org/10.1002/ajim.20472),
  [Galinsky 2000](https://doi.org/10.1080/001401300184297)
- **A proper break wins back hours.** In about two million school tests, scores
  dropped with every hour of the day. A 20 to 30 minute break won back roughly
  two hours of that drop.
  [Sievertsen 2016](https://doi.org/10.1073/pnas.1516947113)
- **Rest, do not just carry on.** Attention recovers best after plain rest and
  worst when you keep going.
  [Helton & Russell 2015](https://doi.org/10.1016/j.cognition.2014.10.001)
- **Breaks make you less tired and more energetic.** Across 22 studies and 2,300
  people. Longer breaks help more.
  [Albulescu 2022](https://doi.org/10.1371/journal.pone.0272460)
- **Get out of the chair.** Four hours of sitting reduces blood flow to the
  brain. A 2-minute walk every half hour prevents it.
  [Carter 2018](https://doi.org/10.1152/japplphysiol.00310.2018)
- **Hard thinking leaves something to clear.** After a full day of demanding
  mental work, a by-product builds up in the part of the brain that plans and
  holds back impulses, and people start picking the quick, easy option. The
  brain does not run out of fuel; it needs time to clear up.
  [Wiehler 2022](https://doi.org/10.1016/j.cub.2022.07.010),
  [Blain 2016](https://doi.org/10.1073/pnas.1520527113),
  [Raichle & Gusnard 2002](https://doi.org/10.1073/pnas.172399499)

**Why 40 minutes.** It ends the block inside that 20 to 45 minute window. Nobody
has tested 40 against 60 head to head, so treat it as a sensible default and
tune it in `config.toml`.

Sources are from PubMed. The app carries the full list with the exact numbers:
20 cards, one on every break screen, all of them in the tray under "Evidence
behind the rules".

## Build

```powershell
.\build.ps1
```

`dist\` is the one output folder. The script builds the release, embeds the
icon and replaces `dist\screen-blocker.exe`, also while the app is running from
it (the running copy keeps the old build until you quit and start it again).
`target\` is cargo's cache; nothing in it is meant to be run.

Needs Rust and Windows PowerShell 5.1 or later. macOS: `macos/build.sh`, output
in `dist/macos/`.

```powershell
cargo test --workspace
```

## Settings

`config.toml` is created beside the exe on first run, with every value
commented. Saved changes apply within about 5 seconds; no restart.

| Key | Default | Meaning |
|---|---|---|
| `work_minutes` | 40 | Screen time that makes a break due |
| `rest_ratio` | 5 | 1 min of rest per this many minutes on screen |
| `rest_min_minutes` / `rest_max_minutes` | 5 / 20 | Bounds on one break |
| `long_break_every_minutes` / `long_break_minutes` | 150 / 25 | Long break; 0 switches it off |
| `wait_for_start` | true | Cover stays until you click Start; false lifts it by itself |
| `pause_minutes` | [30, 60] | Pause lengths in the tray menu; `[]` removes pausing |
| `warn_at_minutes` / `countdown_seconds` | [5, 3, 1] / 60 | Warnings before the break |
| `snooze_minutes` / `snoozes_per_break` | 5 / 1 | The "+5 min" button |
| `away_after_minutes` | 5 | No input for this long counts as away |
| `daily_load_hours` | 4.5 | Screen time per day after which the tray flags it |
| `emergency_exits_per_day` | 2 | Emergency codes per day |
| `calendar_ics_url` | "" | Calendar feed (.ics) for scheduled calls |
| `badge_corner`, `sound` | bottom-right, true | Look |

## Layout

| Path | What |
|---|---|
| `core/` | Scheduler, config, calendar parsing, evidence cards. Pure logic, no OS calls, most of the tests. |
| `src/` | Windows shell: tray, badge, cover, signals (idle, calls, video), raw Win32. |
| `macos/` | macOS shell on the same core, AppKit through `objc2`. |
| `dist/` | Build output and the live `config.toml`, state and log. Not in git. |

Command line: `--demo` runs one fast cycle, `--preview [dir]` renders every
screen to PNG, `--init` writes the default `config.toml` and exits.
