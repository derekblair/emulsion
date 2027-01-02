# Rendering

1. `em render film.em --size 320 --draft -o first.mp4` moves and sounds: show it and go on. `em hear film.em` writes the sound alone and says what is heard when.
2. `em render film.em --size 640 -o film.mp4` takes on 4 cores about a minute a second. Run in background and pass on the minutes left.
3. Without `--size` it is full HD: 4 to 20 times as long, up to 12 GB.
4. `--on a,b,here` shares a render over ssh and resumes from `.parts/`.

Look at frames (`ffmpeg -ss 2 -i film.mp4 -frames:v 1 f.png`) at full size: first, last, where most moves. Stills hide flicker: `-vf crop=iw:2:0:ih/3,tile=1x99` stacks a line of 99 frames: motion draws curves, flicker stripes.

| What is wrong | What helps |
|---|---|
| Blotches in a soft moving distance | `--spp 8` |
| White specks in glass or drops | `--spp 16` |
| What floats over ground hops | Put it into a `def` at `0,0,0` |
| Fur or seeds smear on a fast changing shape | Change it slowly |
| A click is not heard | Quieter wind: `sound wind soft -18` |
