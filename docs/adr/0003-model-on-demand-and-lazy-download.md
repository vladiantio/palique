# Model on demand and lazy download

For "lightweight" to also mean 0 VRAM and minimal RAM at rest, the Whisper model
is not loaded when the service starts: it is loaded on the first dictation with
voice and released after `engine.idle_unload_secs` seconds of inactivity (120 s by
default), accepting ~1–3 s extra on the first transcription after a pause. Keeping
it always loaded on the 4 GB GTX 1650 was ruled out. The model
(`large-v3-turbo-q5_0`, ~570 MB) is downloaded once with `curl -C -` into
`~/.local/share/palique/models/`, automatically on the first dictation or with
`palique model download`/`palique setup`; after that everything works offline. An
energy gate during recording avoids even loading the model when there is no
voice.
