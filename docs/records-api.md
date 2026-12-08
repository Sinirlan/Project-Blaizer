# The leaderboard API of motorhead-server

A `motorhead-server` with `Records On` keeps the official times driven on it and gives them out as JSON, for another
web site to show (motorhead.cc's Highscores page, source "onlineraces"). It is meant to be called by that site's
**backend, server to server**: there are no CORS headers, so a page in a browser on another origin cannot read it.
No sign-in, no key.

## What the server's owner sets up

```
Records On
RecordsDir records
RecordsTop 10
Daily On
DailyDir weekly
WebPort 16080
```

- The server must be able to write both folders. Under the shipped systemd service give full paths in its state
  folder (`RecordsDir /var/lib/motorhead-server/records`, `DailyDir /var/lib/motorhead-server/weekly`).
- **Official from the start** (#864): a time with an unmodified 1998 or patch 3.0 install counts without any setup.
  A pin is only needed for other data: see [Pinning the reference files](#pinning-the-reference-files-daily-pin-id).
- `RecordsTop` is the number of places a table gives (1 to 100, default 10). It can be changed while the server runs.
- The server speaks plain HTTP. For a site elsewhere, put it behind a reverse proxy with HTTPS, and if the proxy
  passes the site's name on (Caddy does), add that name to `WebHosts`: any other name gets `421`. See "The web
  interface" in the hosting guide.

The examples below use `https://status.example.org`.

## Pinning the reference files (`daily pin ID`)

The server has no game data, but it knows the file hashes of the **allowed installs** (#864): the 1998 release and
patch 3.0 (`assets/net/known-installs.txt`, built into the program). The two differ only in text, looks and sounds, so
both drive alike. A time is **official** if

- the driver's files of that track and that car are an allowed install's, or the pinned ones (below), **and**
- the driver's physics tuning is the default one.

So without a pin, an unmodified 1998 or patch 3.0 game sets official times. A **pin** is only for other data (for
example another patch level whose files are not in the table yet): `daily pin ID` remembers the files of a player's
game you trust as the **reference**, and from then on its files count too. Mixed (tracks of one version,
`Data/Material.mat` of another) or edited files count only when pinned.

### Who does what

| Who | Needs | Does |
|---|---|---|
| **The server's operator** | The web page signed in as the owner token or an account with the **admin** role (a moderator may not pin), or the server's console | Presses **Pin files** on the driver's row (or finds the ID and sends `daily pin ID`), checks the result |
| **The reference driver** (can be the same person) | A game install you trust, the same one your players are expected to have | Connects to the server and stays connected until the pin is done |
| The site that reads the API | Nothing | Nothing |

### The reference driver: prepare the game

1. Use an install whose track and car files are **not modded**. What is compared: `Game/TrackN.trk` with the
   collision, materials and spline files it names, `Data/Material.mat`, and `Game/carNN.car` with its collision hull.
   Textures, music and Remaster models are not compared.
2. Have **all the cars** your players may drive, including the patch 3.0 cars 11 to 14. A car the reference install
   does not have is **not pinned**, so any version of that car's files would count.
3. Keep the physics tuning at its defaults (no changed physics values on the Constants page or in `tune.cfg`). The
   pin stores only the files, but your own times count only with default tuning.
4. Connect to the server from the game's multiplayer page and create a race room. Stay in it.

### The operator: send the pin

The server needs `Daily On` and `DailyDir`.

**On the web page** (no console, #838). Sign in as the owner token or an admin. The **Connections** table has a **Files**
column for every connected game: `no files` (the game sent no file hashes, so it cannot be pinned), `allowed` (every
file is an allowed install's or the pinned one), or `differs: 3 tracks, 1 car` (how many tracks and cars are neither;
under a pin, a pinned car the game lacks counts too). Press **Pin files** on the row of the driver you trust and press it again when it asks (**Pin NAME's files?**; it
asks **Replace the pin?** when there is one already). The **Weekly challenge** card then says `Official files pinned from
NAME's game on DATE`, and its **Unpin** button (it asks once more) takes the pin away: only the allowed installs' files
are official then. The same two commands work in the page's **Console** card: `daily pin ID`, `daily unpin`.

The **ID** the console and the API take is the number the server gave the driver's current connection; it is a new one
each time they connect, so look it up now.

**At the server's console** (the program runs in a window or `tmux`):

```
status
daily pin 3
daily
```

`status` lists the connected players, each with the ID in front of the name (it leaves out players who are in the
weekly room, which is why the driver waits in a race room). The log also has it: `NAME (3) connected from ...`.

**From a script** (a systemd or rc.d service with no web browser at hand), send the same commands to the web interface
from the server's machine with `curl`. With the owner token (`WebToken` in the settings file):

```sh
TOKEN='your WebToken'
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:16080/api/admin                     # "players": id and name
curl -H "Authorization: Bearer $TOKEN" --data "daily pin 3" http://127.0.0.1:16080/api/admin
curl -H "Authorization: Bearer $TOKEN" --data "daily" http://127.0.0.1:16080/api/admin      # check
```

With an admin account instead of the token, sign in first (see "Accounts" in the hosting guide) and use the key you
get in place of `$TOKEN`.

### Check that it worked

- The pin answers `the weekly challenge's track and car files are pinned from NAME's game (3): files other than these
  and the allowed installs' make a time unofficial`.
- `daily` now ends with `files pinned from NAME's game on DATE` (before: `no files pinned`), and every connected game
  with the same files shows `allowed` in the Files column.
- `DailyDir/reference.txt` exists. The driver may now disconnect.
- Finish a race or a weekly lap with the pinned game: a line appears in `RecordsDir/records.txt`.

| Answer | What to do |
|---|---|
| `no player 3` | That ID is not connected (any more). Look it up again. |
| `NAME (3)'s game reported no files to pin` | The connection sent no file hashes (a test client or bot). Pin a real game. |
| `this server has no weekly challenge (Daily Off)` | Set `Daily On` and `DailyDir`, then restart the server. |
| `daily pin needs a player id` | Give the number, not the name. |
| `no files are pinned` | `daily unpin` found nothing to take away. |

### What the pin changes

- **It is done once.** The reference is kept in `DailyDir/reference.txt` across restarts. It needs `Daily On`; with
  `Daily Off` only the allowed installs' files are official.
- **It also rules the weekly challenge:** times set with other files are shown there as unofficial.
- **Nothing is judged again.** A race with other files that ended before their pin is never added, and records already kept stay
  after a later pin (`records strike NAME` removes a player's). A room race is judged when it ends; a weekly run
  already on the track keeps the verdict it got when it started.
- **Pin again** when the reference should change. The new pin replaces the old one as a whole. Players whose files
  differ from it and are no allowed install's stop getting official times.
- The check trusts what each game reports about itself. It catches mods and honest differences, not a modified game
  that lies.

## What a time is

- **Race times** are of the official finishers of race rooms, per number of laps.
- **Best laps** are from those races and from the official laps of the weekly challenge.
- A player appears **once per table**, with their best time. A player is known by their identity key if their game
  has one, else by name (any case). The name shown is the newest one.
- The server's owner can remove a player (`records strike NAME`).

## `GET /api/records/meta`

What can be asked for. No parameters.

```json
{"api":1,"updated":1796425789,"top":10,
 "tracks":[{"track":1,"name":"RedRock"},{"track":2,"name":"NolbyHills"}],
 "cars":[{"car":1,"name":"Kobra X3"},{"car":2,"name":"Adder Mk2"}],
 "laps":[3,5]}
```

(shortened: there are 8 tracks and 14 cars)

| Field | Meaning |
|---|---|
| `api` | Version of this format, now `1`. |
| `updated` | When the newest time on the leaderboard was set (Unix seconds, UTC); `0` while it is empty. |
| `top` | The most rows a table gives (`RecordsTop`). |
| `tracks` | Track numbers and names. |
| `cars` | Car numbers and names. 11 to 14 are the patch 3.0 cars. |
| `laps` | The lap counts that have at least one race time, smallest first. Empty while there is none. |

## `GET /api/records`

| Parameter | Values | Without it |
|---|---|---|
| `kind` | `lap` (best lap) or `race` (race time) | `lap` |
| `laps` | 1 to 255; **needed with `kind=race`**, refused with `kind=lap` | |
| `track` | 1 to 8 | a table for each of the 8 tracks |
| `car` | car numbers 1 to 14, commas between (`1,13`; `%2C` is fine) | every car |
| `top` | 1 to 100; more than the server's `RecordsTop` gives `RecordsTop` | `RecordsTop` |

With a `car` list a player's row is their best in any of those cars. An empty value (`car=`), an unknown parameter or
one given twice is an error: leave out what you do not need.

```
GET /api/records?kind=race&laps=3&track=8&car=1,13
```

```json
{"api":1,"updated":1796425789,"tables":[
  {"track":8,"rows":[
    {"rank":1,"name":"Ann","car":13,"ms":110250,"laps":3,"wet":false,"source":"room","at":1796119200},
    {"rank":2,"name":"Bob","car":1,"ms":112900,"laps":3,"wet":true,"source":"room","at":1796236200}]}]}
```

`tables` is in track order; a table without times has `"rows":[]`.

| Field of a row | Meaning |
|---|---|
| `rank` | 1 is the fastest. Equal times: the earlier one ranks higher. |
| `name` | The player's name, **as the player typed it**: escape it before putting it into HTML. |
| `car` | Car number (names in `meta`). |
| `ms` | The time in whole milliseconds: the best lap (`kind=lap`) or the whole race (`kind=race`). |
| `laps` | The laps of the race the time was set in; `0` for a weekly challenge lap. |
| `wet` | `true` if it was driven in rain. |
| `source` | `room` (a race room) or `weekly` (the weekly challenge). |
| `at` | When it was set (Unix seconds, UTC). |

New fields may be added; ignore what you do not know. `api` is raised only if a field goes away or changes meaning.

## Caching

Every `200` carries `Cache-Control: public, max-age=60` and an `ETag`. Keep the answer for a minute, then ask again
with `If-None-Match: <the ETag>`: if nothing changed, the answer is `304 Not Modified` with no body.

## Errors

| Status | Why |
|---|---|
| 400 | A bad parameter; the body is `{"ok":false,"text":"..."}`, the text says which. |
| 404 | `Records` is off on this server. |
| 405 | Not a `GET`. |
| 421 | The server was asked under a name it does not know (`WebHosts`). |
| 429 | Too many requests: one address may make 10 a second (a burst of 20). |
| 503 | The server is busy: one address gets 4 requests at once. |

## Example (PHP, with a cache file)

```php
<?php
/** One request to the game server's leaderboard, kept for a minute. Null if there has never been an answer. */
function mh_records(array $query = [], string $path = '/api/records'): ?array
{
    $url = 'https://status.example.org' . $path . ($query ? '?' . http_build_query($query) : '');
    $file = sys_get_temp_dir() . '/mh-records-' . sha1($url) . '.json';
    $kept = is_file($file) ? json_decode((string) file_get_contents($file), true) : null;
    if ($kept && time() - filemtime($file) < 60) {
        return $kept['data'];
    }

    $etag = '';
    $ch = curl_init($url);
    curl_setopt_array($ch, [
        CURLOPT_RETURNTRANSFER => true,
        CURLOPT_CONNECTTIMEOUT => 2,
        CURLOPT_TIMEOUT => 4,
        CURLOPT_HTTPHEADER => $kept ? ['If-None-Match: ' . $kept['etag']] : [],
        CURLOPT_HEADERFUNCTION => function ($ch, string $line) use (&$etag): int {
            if (stripos($line, 'ETag:') === 0) {
                $etag = trim(substr($line, 5));
            }
            return strlen($line);
        },
    ]);
    $body = curl_exec($ch);
    $status = curl_getinfo($ch, CURLINFO_RESPONSE_CODE);

    if ($status === 200) {
        $data = json_decode((string) $body, true);
        if (is_array($data) && ($data['api'] ?? null) === 1) {
            file_put_contents($file, json_encode(['etag' => $etag, 'data' => $data]), LOCK_EX);
            return $data;
        }
    }
    // 304: nothing new. Anything else: the server is away, and the last answer is better than none.
    // Either way, the next try is in a minute.
    if ($kept) {
        touch($file);
    }
    return $kept['data'] ?? null;
}

$meta = mh_records([], '/api/records/meta');
$cars = array_column($meta['cars'] ?? [], 'name', 'car');

// "Best Lap"; for "3 Laps": ['kind' => 'race', 'laps' => 3]. For a car filter: 'car' => '1,13'.
foreach (mh_records(['kind' => 'lap'])['tables'] ?? [] as $table) {
    foreach ($table['rows'] as $row) {
        printf(
            "%d. %s, %s, %d:%06.3F\n",
            $row['rank'],
            htmlspecialchars($row['name']),
            htmlspecialchars($cars[$row['car']] ?? '#' . $row['car']),
            intdiv($row['ms'], 60000),
            ($row['ms'] % 60000) / 1000
        );
    }
}
```

By hand:

```sh
curl -i https://status.example.org/api/records/meta
curl 'https://status.example.org/api/records?kind=race&laps=5&track=8&top=3'
```
