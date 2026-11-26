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
| `work_minutes` | 50 | Screen time that makes a break due. The author runs 40. |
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

## Why short focus blocks

The app ships its own evidence list: 20 cards, one shown on every break screen,
all in the tray under "Evidence behind the rules" (`core/src/science.rs`). The
ones that bear on block length, with abstracts re-read on PubMed:

| Finding | Numbers | Source |
|---|---|---|
| Frontal blood flow is lower after 20 min of sustained attention, and reaction time slows whether or not people feel tired | right middle frontal gyrus −5.4 %; slowing −0.2 % to +30.7 %, r = 0.06 with rated fatigue; n = 15 | Lim et al. 2010, NeuroImage, [doi:10.1016/j.neuroimage.2009.11.020](https://doi.org/10.1016/j.neuroimage.2009.11.020) |
| 45 min of self-control tasks puts sleep-like delta waves over the frontal cortex | rated fatigue and sleepiness did not differ; n = 44 | Ordali et al. 2024, PNAS, [doi:10.1073/pnas.2404213121](https://doi.org/10.1073/pnas.2404213121) |
| A day of hard control work leaves more glutamate in the lateral prefrontal cortex | 6.25 h hard vs easy tasks: glutamate p = .03, glutamate/glutamine diffusion p = .02, none in visual cortex; 24 vs 16 people | Wiehler et al. 2022, Curr Biol, [doi:10.1016/j.cub.2022.07.010](https://doi.org/10.1016/j.cub.2022.07.010) |
| After hours of hard control work, choices turn impulsive while accuracy holds | from about hour 4.5 of 6; n = 52 | Blain et al. 2016, PNAS, [doi:10.1073/pnas.1520527113](https://doi.org/10.1073/pnas.1520527113) |
| This is not an empty tank | brain: about 20 % of resting oxygen at 2 % of body weight; a hard task shifts local blood flow 5 % or less, whole-brain oxygen use not at all | Raichle & Gusnard 2002, PNAS, [doi:10.1073/pnas.172399499](https://doi.org/10.1073/pnas.172399499) |
| Short breaks change how you feel more than how you perform | fatigue d = 0.35, vigor d = 0.36, performance d = 0.16 (not significant); longer breaks gain more; 22 samples, N = 2335 | Albulescu et al. 2022, PLoS One, [doi:10.1371/journal.pone.0272460](https://doi.org/10.1371/journal.pone.0272460) |
| Walking 2 min every 30 min keeps brain blood velocity from falling | +0.6 cm/s against −3.2 cm/s after 4 h seated, P = .02; n = 15 | Carter et al. 2018, J Appl Physiol, [doi:10.1152/japplphysiol.00310.2018](https://doi.org/10.1152/japplphysiol.00310.2018) |

What this does **not** prove:

- No trial compares one block length with another. Not 25, 40, 52, 60 or 90 min.
- The measured gain from a short break is in fatigue and vigor. The performance
  effect is small and not significant.
- The glutamate result is one study and has not been replicated.

So "a shorter block is more productive" is an inference: the markers of time on
task appear inside 20 to 45 minutes, they do not track how tired you feel, and
a 40-minute block ends inside that window where a 60-minute one runs past it.
The defaults are conventions inside these bounds. Change them freely.

Numbers that are not in a PubMed abstract (−5.4 %, the p values, group sizes)
were read from the full texts when the evidence list was written.

## Layout

| Path | What |
|---|---|
| `core/` | Scheduler, config, calendar parsing, evidence cards. Pure logic, no OS calls, most of the tests. |
| `src/` | Windows shell: tray, badge, cover, signals (idle, calls, video), raw Win32. |
| `macos/` | macOS shell on the same core, AppKit through `objc2`. |
| `dist/` | Build output and the live `config.toml`, state and log. Not in git. |

Command line: `--demo` runs one fast cycle, `--preview [dir]` renders every
screen to PNG, `--init` writes the default `config.toml` and exits.
