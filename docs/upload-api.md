# Race reports: what motorhead-server and motorhead-upload send to a leaderboard site

The push counterpart of the [records API](records-api.md) (#835). A `motorhead-server` with `Upload On` writes one JSON
document for each official race into its `UploadDir` (the outbox). The small program `motorhead-upload`, on the same
machine, adds the server's API key and POSTs each document to the leaderboard site's `uploadracelog` address. The server
itself does no HTTPS and holds no key. Setup: [the hosting guide](server.md), "Upload to motorhead.cc".

## What counts as a race

- **Official races only,** with official rows only: the same rule as the records. A row is official when the player's
  track and car files match the files pinned with `daily pin ID` and the tuning is the default. Without a pin nothing is
  written, and the server's start log says so.
- **Room races** (`"mode":"race"`): one document when the race ends. A player who did not finish (still driving, or
  left) has `status` `dnf` and `raceTimeMs` 0.
- **Only players whose game said who they are:** a row appears only if the game sent its profile (team, gearbox, controller,
  paint). A bot or a test client sent none and is left out: the site takes no other gearbox or controller value.
- **Weekly challenge laps** (`"mode":"weekly"`): one document for each official lap of the weekly challenge, whether
  or not it is the player's best of the week. A void lap (a respawn, too short, a clock that does not add up) is not
  sent. The document has one row and `laps` 1: `position` 1, `status` `finished`, `raceTimeMs` and `bestLapMs` both
  the lap's time, `bestLapStartsAtMs` 0, `startedAt` the UTC time the lap began. `raceRecording` is the lap's own ghost
  tape (one car, one lap, its clock from 0 at the line), so it is written a moment after the lap ends, once the
  server has the car's first state past the line, or when the run ends. A lap the server holds no states of has no
  recording. The profile is the one the game last sent before the lap ended.

## The request

`POST` of `Content-Type: application/json`; the body is the document below with `apiKey` added as its first member.
The answer is JSON: `{"success":true,...}` or `{"success":false,"message":"..."}`.

```json
{
  "apiKey": "…",
  "schemaVersion": "1.0",
  "serverName": "My Motorhead server",
  "raceId": "1eed7554-e64d-48c1-95f1-d833ff3e7eae",
  "startedAt": "2026.12.06 11:34:40",
  "mode": "race",
  "track": "nolbyhills",
  "laps": 1,
  "conditions": "dry",
  "results": [
    {
      "position": 1,
      "playerName": "Player",
      "team": "ABC",
      "car": "kobra x3",
      "gearbox": "manual",
      "controller": "keyboard",
      "status": "finished",
      "raceTimeMs": 72550,
      "bestLapMs": 72550,
      "bestLapStartsAtMs": 0,
      "color": "#3C64FF",
      "carColors": { "primary": "#4B5B22", "secondary": "#C04E00", "accent": "#FFFFFF" }
    }
  ],
  "raceRecording": "AAAA… (base64 of the race's .MHNT recording, or null)"
}
```

| Field | Meaning |
|---|---|
| `serverName` | the server's `Name` setting; it has to be the name the site knows the API key by |
| `raceId` | a UUID v4, new for each race; also the file's name in the outbox |
| `startedAt` | UTC at GO (a weekly lap: when it began), `YYYY.MM.DD HH:MM:SS` |
| `mode` | `race` (a room's race) or `weekly` (a weekly challenge lap) |
| `track` | the game's name in lower case: `redrock`, `nolbyhills`, `neocity`, `atlantika`, `okkunspeedway`, `olympos`, `ruhrstadt`, `goldbridge` |
| `car` | the game's name in lower case, **spaces and hyphens kept**: `kobra x3`, `adder mk2`, `python v12`, `serpent`, `asc ii`, `avalanche`, `asc`, `resonic`, `r-build 2`, `titan`, `dominator`, `python menace`, `venom`, `superbee` (the sandbox refuses `kobra-x3` and `r-build-2`) |
| `status` | `finished` or `dnf` (the site has no third value; a player who left is `dnf`) |
| `team` | the player's team tag, `""` for none |
| `conditions` | `dry` or `wet` (light and heavy rain are both `wet`) |
| `position` | the true place in the race; unofficial rows are left out, so there can be gaps |
| `gearbox` | `manual` or `automatic` |
| `controller` | `keyboard`, `gamepad` or `wheel`; the device the player finished with (a mouse counts as `keyboard`) |
| `bestLapStartsAtMs` | the race time at which the best lap began |
| `color`, `carColors` | `#RRGGBB`; the player's colour, and the car's three paint colours |
| `raceRecording` | the race's recording, in base64, about 0.5 MB a minute before base64's third; `null` when none was kept |

## What the uploader does with an answer

| Answer | Then |
|---|---|
| `2xx` with `"success":true` | the file moves to `sent/` (the newest `SentKeep`, default 100, stay) |
| `409` (the `raceId` is there already) | counts as sent: the file moves to `sent/` |
| `2xx` with `success:false`, or another `4xx` except those below | the file moves to `rejected/`, the site's `message` is logged, it is not sent again (`400 The race data is invalid.` names no field) |
| `413` | as above, with a note that the site's request size limit is too small for the document |
| `401`, `403`, `404`, a redirect | the program stops with exit status 1 and moves nothing: the address or the key is wrong |
| `429`, `408`, `5xx`, no connection | it waits (the `Retry-After`, or 1, 2, 4 ... 300 seconds) and tries the same file again; nothing is lost while the site is away |

Oldest file first, one at a time. A report the site refused can be moved back out of `rejected/` by hand to be tried
again. If the program is killed between the site's answer and the file's move, that file is sent once more and the
site answers 409, which is fine.

## Open points with the site

Found out against the sandbox on 2026-12-06 (it answers `400 The race data is invalid.` without naming the field, so
each value was probed): the key belongs to a server name (`Blaizer Server` in the sandbox); `mode` is accepted; a real
175 KB recording (a 219 to 234 KB body) is accepted, and an empty `raceRecording` too; `#RRGGBB` colours, an empty `team`,
`wet`, and `dnf` with `raceTimeMs` 0 are accepted; the values listed above are the only ones tried that the site takes; a
repeated `raceId` is answered `409`; a 6 MB body passes the size limit. A weekly lap's report (`"mode":"weekly"`, one
row, a 78 KB lap tape, a 103 KB body) and one with `"raceRecording":null` are accepted too (2026-12-06).

Still to agree with the site: the production address (the sandbox is `uploadracelog_sandbox.php`), and how it shows a
weekly lap.
