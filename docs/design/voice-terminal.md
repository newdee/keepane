# Speaking into a pane from the terminal

Decided 2026-12-09 ("用浮框加状态栏，右Ctrl"). The look was chosen from a local demo (popup + status bar; in git history at
`e2b5feb:docs/design/voice-terminal-demo.html`).

## What it does

- Hold Right Ctrl and speak. Let go: the words are pasted into the pane
  that had the keys at the press. No Enter is sent.
- Tap Right Ctrl (shorter than 0.3 s): it records until the next tap.
- Less than 0.5 s of sound recorded while held: a slip, nothing is sent.
- Esc cancels. keepane takes the Esc; the pane does not get it.
- Right Ctrl with another key is a chord (Right Ctrl+C). The recording it
  began is dropped without a message. The key goes on as before.
- `voice` does what a tap does. It is for macOS and Linux, whose terminals
  never report a modifier alone or a key's release; bind it to a key.
- A recording is sent at 118 s (CrispASR takes at most 120 s).

## Where things happen

1. The client sends raw console key records (`ClientMsg::Key`). On Windows
   they include key releases and Ctrl alone. Right Ctrl is `VK_CONTROL`
   with `ENHANCED_KEY` in the control state.
2. The server records (`src/mic.rs`), draws, transcribes and pastes
   (`src/server/voice.rs`). One process holds all of it, so the target pane,
   the waveform and the result need no protocol change.
3. The microphone opens on its own thread at the press, so the first words
   are not lost. The box shows only after 150 ms, so a chord typed quickly
   draws nothing.
4. While it records or is heard, `render_all` asks for a frame every 50 ms.
5. Speech to text is the phone page's: `asr::global().transcribe` with
   `web-asr-bin`/`web-asr-model`. The language is CrispASR's guess
   (checked 2026-12-09: a Chinese sentence came out the same with `-l auto`
   and `-l zh`).
6. The words go in as a paste (`encode_paste`, bracketed when the pane
   asked for it). A pane gone meanwhile: they go to the paste buffer.

## The microphone

| System | How | Why |
| --- | --- | --- |
| Windows | cpal (WASAPI) | in-process, no tool to install |
| macOS | cpal (Core Audio) | same |
| Linux | `arecord -t raw -f S16_LE -r 16000 -c 1` | the release build is static musl; cpal needs ALSA's shared library |

Sound is mixed to mono and reduced to 16 kHz (average of the frames each
output sample covers, counted in integers so nothing drifts).
`KEEPANE_MIC_FILE` plays a WAV instead, in real time: the tests use it.

## The display

- Box: 5 rows over the target pane, above the cursor's line and the row
  above it (an agent's input box keeps its top edge), else below, else at
  the pane's top. No box in a pane narrower than 28 or lower than 5.
- Title `● recording 0:03`, target `→ %2` on the right. Two waveform rows
  mirrored about the line between them: lower blocks on top, inverse lower
  blocks below. Newer columns are brighter. Grey while it is heard.
- Footer: how to end it (`let go: to text · Esc cancels`).
- Status line: the right side becomes `● 0:03 → %2`, then `⠋ to text…`.
- Messages after: `✓ into %2 (Enter sends it)`, `cancelled`, `too short`,
  `heard no words`, `cannot record: …`, `speech to text is not installed`.

## Not done

- No Silero VAD auto-stop: the key decides when speech ends.
- One recording at a time for the whole server; another client is told so.
