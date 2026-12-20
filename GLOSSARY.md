# Palique

Local voice dictation context: turns microphone speech into text and delivers it to the application the user is using.

## Language

**Palique**:
The voice dictation system. The project's proper name.

**Dictation**:
The full cycle from when recording starts until the transcription is delivered to its destination.
_Avoid_: session, capture, take

**Recording**:
Phase of the dictation in which microphone audio is captured.
_Avoid_: listening

**Transcribe**:
Phase of the dictation in which the recorded audio is turned into a transcription.

**Transcription**:
The text resulting from transcribing a dictation. It is the only thing delivered.
_Avoid_: result, output

**Delivery**:
Final phase of the dictation in which the transcription reaches its destination.
_Avoid_: paste, typing

**Delivery target**:
Place where the transcription ends up: the cursor of the focused window or the clipboard.

**Cursor insertion**:
Delivery in which the transcription is typed at the cursor position of the focused window, as if typed.
_Avoid_: auto-paste

**Clipboard delivery**:
Delivery in which the transcription replaces the clipboard contents.
_Avoid_: copy, clipboard mode

**Clipboard fallback**:
Clipboard delivery that replaces a failed cursor insertion, so the transcription is not lost.

**Last transcription**:
The most recent transcription of the current session, kept so it can be copied again.

**Service**:
Background process that keeps Palique's state, the tray icon, and the transcription engine, and handles commands over a socket.
_Avoid_: daemon

**State**:
Palique's situation reflected in the tray icon: idle, recording, transcribing, ready, or error.
_Avoid_: mode
