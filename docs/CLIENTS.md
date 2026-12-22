# Playing games in a native app

What an app with no web view (a TV, a phone, a computer) asks this module so that it can play a game itself. The routes, with
the shape of every answer, are in [`api.json`](../api.json), under `/api/v2/modules/wittyplay`; the names in `code` here are
its operation ids. This page says what order they go in, and what is said on the stream, which a list of routes can't.

Everything is the app's own account's. A refusal is a problem with words for the person: show them as they are.

## 1. Before the game

| Ask | For |
|---|---|
| `listGameModes` `?client=native` | How this server can send a game to a native app, best first |
| `checkGame` | Whether the game can be played here, and why not |
| `getConsoleControls` `?game=&device=` | The controller: what it has, how it is mapped as it comes, what the person changed, their layout for each shape of screen |
| `resolveGameProfile` | The controller profile for this game and controller |
| `getGameSettings` `?item=` , `getGameSettingsSchema` | The person's settings, resolved, and what each is |
| `listGameEmulators` | Standalone emulators that can play it, for a console with no core |

## 2. Start it

1. `prepareGame`, again and again until `state` is `ready`. A packed game is unpacked first: `done` of `total` is how far.
2. `playGame` `{"resume": true, "client": "native", "device": "Living room"}`. It answers a **PlaySession**: `id` is the `sid` of
   every route below, and `modes` is how to connect.
3. Connect (part 3) with the first mode the app can use. If it fails, try the next.
4. When connected, `getPlay` once: by then the core has said what it can do, so `screens` is there.

`listGamesPlaying` says what the account is playing on another device; connect to its `id` to go on here.
`stopPlay` ends the game and saves it; `?save=false` leaves the resume state as it was. Closing the connection doesn't end the
game: it waits, and ends by itself after a while.

| `playGame` refuses | Meaning |
|---|---|
| 403 | This profile may not play it |
| 409, `rig: true` | It plays only on another computer |
| 409, `reason: "gpu"` | It needs a graphics card this server doesn't have |
| 422, `encrypted: true` | A protected game: nothing here opens one |
| 503 | As many games as the server allows are being played |

## 3. Connect

### The hello

A device says this first, over either way:

```json
{
  "type": "hello", "v": 2, "app": "WittyMedia 1.0", "device": "tv-3f2a", "name": "Living room",
  "video": ["h264"], "audio": ["opus"], "seats": [0],
  "display": {"hz": 60, "width": 1920, "height": 1080}, "maxKbps": 20000
}
```

- `device` stays the same for one device: connecting again takes its own place instead of a second one.
- `watch: false` is a controller only, such as a phone: no picture and no sound.
- `seats` are the players it is, from 0. Left out, it gets the first nobody is. Someone who joined another's game has the
  seat they were given, whatever they say.

The answer is a **StreamInfo**: the formats chosen, the size, `aspect` (width over height to draw at), `turns` (quarter turns
anticlockwise), the sound's rate, who has which seat, and whether the game reads motion.

### WebRTC (`webrtc`)

`offerPlayStream` with `{"hello": {…}, "sdp": "<offer>"}` answers `{"stream": StreamInfo, "sdp": "<answer>"}`.

- The offer has a video and an audio section, both `recvonly`, and two data channels: `input` (not ordered, no resends) and
  `events` (ordered). No ICE servers. Gather candidates before sending: there is no trickle.
- H.264 constrained baseline, or VP8. Opus, 48 kHz stereo, 10 ms packets.
- An offer is at most 64 KiB. Eight may come at once, then one a minute.

### WebSocket (`ws-h264`, `ws-jpeg`)

`openPlayStreamSocket`, signed in as any other call. Send the hello as the first text, within 5 seconds. The StreamInfo comes
back as text. After that, text is what `events` carries, and binary is input one way and picture and sound the other:

| First byte | Rest (little-endian) |
|---|---|
| `0x11` | u8 flags (bit 0: keyframe), u32 frame number, u32 timestamp in 90 kHz, one frame of H.264 in Annex B with its parameter sets before each keyframe |
| `0x12` | u32 timestamp in 48 kHz, one packet of Opus |
| `0x03` | u32 sample rate, signed 16-bit stereo. For a device whose first `audio` isn't `opus` |
| `0x02` | One JPEG. For a device whose first `video` is `jpeg` |

Both timestamps start together. Show a frame as soon as it is decoded. A message from the device is at most 4096 bytes. Four
sockets may be open to one game.

### Refusals

| Code | Status | Meaning |
|---|---|---|
| `bad-hello` | 400 | The hello can't be read, or is of another version |
| `no-session` | 404 | No such game is being played, or it isn't theirs to watch |
| `too-large` | 413 | The offer |
| `no-codec` | 415 | Nothing the device takes can be sent |
| `busy` | 429 | Too many connections: wait as `Retry-After` says |
| `failed` | 500 | Try the next mode |

Over a WebSocket the same comes as `{"type": "error", "code": "…", "text": "…"}`, and the socket closes.

## 4. Input

Binary and little-endian, on the `input` channel or the WebSocket.

**A controller:** 11 bytes, 13 with triggers, 17 with a number.

| Bytes | |
|---|---|
| 0 | The player, 0 to 7 |
| 1–2 | u16, a bit for each button |
| 3–4, 5–6 | Left stick X, Y: i16, up is negative |
| 7–8, 9–10 | Right stick X, Y |
| 11, 12 | L2, R2: 0 to 255. Set their bits too, once pressed far enough |
| 13–16 | u32 of the app's own, which comes back in frame records |

| Bit | Button | Bit | Button | Bit | Button | Bit | Button |
|---|---|---|---|---|---|---|---|
| 0 | Bottom face | 4 | Up | 8 | Right face | 12 | L2 |
| 1 | Left face | 5 | Down | 9 | Top face | 13 | R2 |
| 2 | Select | 6 | Left | 10 | L | 14 | L3 |
| 3 | Start | 7 | Right | 11 | R | 15 | R3 |

Send the whole state when anything changes and every 250 ms, as nothing is sent twice. Let everything go when a menu opens or
the app leaves the front.

**One finger**, for a `pad` with `pointer`: `0xFF`, u8 pressed, i16 X, i16 Y, each -32767 to 32767 across the whole picture.
**Several:** `0xFE`, u8 how many (10 at most), then for each: u8 id, u8 pressed, i16 X, i16 Y. Send a release three times.
Touch is the first player's.

**Motion**, while the game reads it: `0xE1`, u8 player, three i16 of acceleration in 1/4096 g, three i16 of turning in 1/16
degree a second. X is right, Y up, Z towards the player.

**Timing**, all of it optional:

| First byte | From | Rest |
|---|---|---|
| `0xF1` / `0xF2` | app / server | f64 of the app's clock / the same, then i64 of the server's Unix nanoseconds |
| `0xF3` | app | u8: 1 for a record of every frame |
| `0xF4` | server | u8 keyframe, u32 frame, u32 input number, u32 RTP timestamp, u32 size, eight i64 Unix nanoseconds |
| `0xF5` | app | u8: 0 fastest, 1 balanced, 2 steadiest |
| `0xF6` | app | i16 of tenths of a millisecond to make frames later by, once |
| `0xF7` | app | A keyframe is needed |
| `0xF8` | app | The app decodes frames itself |

## 5. Text, both ways

| The app says | |
|---|---|
| `{"type": "seats", "ports": [0, 1], "take": false}` | These are its players now. `take` takes one that another device has |
| `{"type": "report", "hz": 60, "delayMs": 12, "rttMs": 3}` | Its screen's rate, and how late frames are |
| `{"type": "stats", "on": true}` | Send `stats` once a second |

| The server says | |
|---|---|
| `stream` | A new StreamInfo: draw by this one |
| `seats` | Who has which player now |
| `rumble` `{port, effect, motor, strength, ms}` | `motor` is `strong` or `weak`, `strength` 0 to 65535. Stop after `ms` unless it is said again |
| `led` `{index, state}` | A light of the console's |
| `motion` `{port, accel, gyro, hz}` | The game reads this player's movement now, or stopped |
| `stats` | The game's numbers |
| `error` `{code, port, text}` | `seat-taken`, `bad-seat`, `bad-message`. The connection goes on |
| `ended` `{code, text}` | `stopped`, `quit`, `crashed`, `idle`, or `evicted` when newer devices took its place |

## 6. While playing

`actPlay` with a `type`. It answers `{"ok": true}`, or 422 with words when the game can't do it.

| Type | With |
|---|---|
| `save`, `load` | `slot`, and `name` for a save |
| `keep` | Writes the resume state now and says if it couldn’t be: before stopping a game from a remote |
| `undo` | Takes the last load back |
| `reset` | |
| `pause`, `rewind` | `on` |
| `speed` | `value`. Answers the `speed` it is held to |
| `advance` | `value` frames |
| `disc` | `slot`, from 0, of `discs` |
| `device` | `port`, `device`: a controller of `devices` |
| `option` | `key`, `text`: an option of the core (`getGameCoreOptions`) |
| `swap` | The two screens change places |
| `screens` | `text`: a layout of `screens.layouts`. Without it, says how they are now |

`swap` and `screens` answer `{"ok": true, "screens": {"layouts": ["stacked", "side", "big", "single"], "layout": "stacked",
"swapped": true}}`. A PlaySession has the same `screens` when the game can do this; without it, leave **Swap screens** out.

**Memory cards:** `memoryCards` in a PlaySession is how many the console takes. The game's own save, which is what is on
them, is `exportGameBattery` and `importGameBattery`; a new one is refused with 409 while the game is being played.

**A picture:** `getPlayScreenshot` answers one, `keepPlayScreenshot` keeps it with the game.

### On-screen controls

`saved.layouts` of `getConsoleControls` has the person's arrangement by shape of screen: `phone-portrait`, `phone-landscape`,
`tablet-portrait`, `tablet-landscape`, `desktop`, `tv`. What a layout leaves out is where `defaults.touch` has it. Save one with
`putConsoleControls`, or put it back with `data: null`:

```json
{
  "kind": "layout", "key": "phone-landscape",
  "data": {
    "controls": {"face": {"x": 0.85, "y": 0.6, "size": 0.3, "opacity": 0.6}},
    "menu": {"x": 0.5, "y": 0.05}, "touchbar": {"x": 0.5, "y": 0.95},
    "screens": [{"x": 0.3, "y": 0.5, "size": 0.6}, {"x": 0.75, "y": 0.5, "size": 0.4}],
    "faceTogether": true, "screensTogether": false
  }
}
```

`faceTogether` and `screensTogether` are the editor's **Face buttons together** and **Screens together**: whether dragging one
moves the rest with it. The places are saved one by one either way.

### Vibration, lights and hints

Settings of the person, a console or a game, in `getGameSettings` as `resolved.values`, saved with `putGameSettings`:

| Key | |
|---|---|
| `controller.rumble` | 0 to 1. Multiply every `strength` by it; 0 is off |
| `controller.lights` | 0 to 1. Multiply a light's brightness by it; 0 is off |
| `controller.hints` | **Button hints**: whether menus and the starting screen say which button does what |

### The picture's effects

`getGameSettingsSchema` has `effects`: the steps in the order they are done, each with the setting that says how much, the value
that leaves it out, its numbers, and the formula as text. The browser's shader takes its numbers from the same file, so an app
that follows it draws the same picture. `turns`, `display.rotate` and `display.aspect` are applied to the finished picture.
Leave out a step with `motion` for someone who asks their device for less motion.

## 7. Together

| Do | Request | Answer |
|---|---|---|
| Make a code | `invitePlay` `POST /play/{sid}/invite` | `{"code": "BCDF", "expiresAt": 1790000000}` |
| Join | `joinPlay` `POST /play/join` `{"code": "BCDF"}`, or `{"room": "<sid>"}` for a friend's open game | A **PlayJoined** |
| Accept an invite | `acceptOnlineInvite` `POST /games/online/invites/{id}/accept`, no body | A **PlayJoined**, and `route` |
| See who is in | `listPlaySeats` `GET /play/{sid}/seats` | `{"host": {…}, "seats": [{"userId", "name", "seat", "since"}]}` |
| Move someone | `movePlaySeat` `PUT /play/{sid}/seats/{user}` `{"seat": 2}` | The same. Only the host |
| Leave | `leavePlaySeat` `DELETE /play/{sid}/seats/me` | 204; 404 when they had no seat |

```json
{"sid": "…", "userId": 9, "seat": 1, "itemId": 7, "title": "…", "console": "…", "host": "Sam", "yours": false}
```

- `userId` is the person who joined. `seat` is 1 to 7, `-1` when every seat is taken and they can only watch, and 0 with
  `yours: true` when the game is their own.
- `me` is whoever asks, wherever a seat route takes a person. Anyone may give up their own seat; only the host may free or
  move another's. The host has no seat to give up.
- When the host moves someone, `listPlaySeats` says so; connect again to be the new player. A device that joined can't be any
  other: `seats` for one answers `bad-seat`.
- After joining, `getPlay` and connect as in part 3. What `actPlay` does stays the host's.
- 403 when this profile may not play the game, 404 for a wrong or old code, 429 after too many wrong ones.

## 8. A game in a standalone emulator

`playGameEmulator` `{"emulator": "<id of listGameEmulators>", "device": "…"}` answers an **EmulatorSession**. Its paths are from
the server's root.

- **With `connect`:** `POST` it `{"hello": {…}, "offer": "<offer>"}` for a StreamConnected, as with WebRTC above.
- **With `socket`:** the same messages as `openPlayStreamSocket`, for a device with no WebRTC or a network that doesn't carry it.
- **With `desktop`:** its window is shown as a desktop, by VNC (RFB) on the socket `/kasm/{id}/{desktop}`, with sound on
  `/kasm/{id}/{desktop}/sound?as=pcm`, and controllers on `desktopInputSocket`.

The picture is H.264 and the sound Opus, nothing else. Controllers are the same bytes. There are no seats, rumble, lights,
motion, save slots or speed: `pause`, `resume` and `stop` are what there is. `width`, `height` and `fps` are what it is sent at.
