<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg">
    <img src="docs/logo.svg" alt="Bask" height="60">
  </picture>
</h1>

### Make videos, including the sound, with pure code.

A pure Rust, low-footprint, highly performant rendering engine for photorealistic images and videos, designed to work with modest open-weight LLMs.
**No AI video model. No GPU. No Blender.**

[Watch the films](https://miombo.com/bask/#films) or [see a frame rendered with WebAssembly](https://miombo.com/bask/#webassembly).

https://github.com/user-attachments/assets/c8b1e18e-cfaa-4c30-9043-27bf53bd3ab1

These lines are the whole film. DeepSeek, an open-weight model, wrote them:

```
// A swimming pool from above, sun nets on the floor.
pool 1300 950
sun 35 left
sky clear
look digital grain .2 white 5600K ev -1.2 contrast 1.4 saturation .75
sound birds
sound splash far soft
shot 5s 45mm f8 from 120,260,300 to 120,260,300 on 0,-20,-150 still
```

## Make your own

Paste this into Claude Code, Codex, Gemini or any other coding agent. It installs the rest.

```text
Make me a 6-second film with Bask: the evening sun glittering on the open sea.
How it works: https://raw.githubusercontent.com/MiomboAI/bask/main/skills/bask/SKILL.md
```

## Any model can direct

**GPT-6.3-Astra**, [194 words](scenes/freighter.em):

https://github.com/user-attachments/assets/22b8f7b5-76bb-46b4-bfa8-8b45c7e9e561

**GPT-6.3-Astra** again, [158 words](scenes/bubble.em), the bubbles' flight steadied by Claude:

https://github.com/user-attachments/assets/9e567840-7db2-4c95-a2c0-34bb74aba50f

**Kimi K3.2 Flash**, [7 lines](scenes/kimisea.em):

https://github.com/user-attachments/assets/96e72f0b-228a-4f2b-94da-89c3a2f3c54c

## Sunflowers, a field, a kitchen, a forest

**Sunflowers**, [12 lines](scenes/sunflowers.em), wind, bees and lark included:

https://github.com/user-attachments/assets/7328984f-8eab-4cfd-aa23-9751efe408b2

**Poppies, coffee, pancakes and more:**

https://github.com/user-attachments/assets/24e7219c-320c-4275-903f-fa31da7593ab

## Beside Sculta

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/beside-sculta-dark.svg">
  <img src="docs/beside-sculta.svg" alt="Bask beside Sculta with its renderer Jolteon: processor time, tokens, memory and mistakes found" width="640">
</picture>

[Every number, the scenes and how to run it yourself](evals/duel/BOARD.md)

## Why it is different

- **Cheap models can do it.** A film is a few lines, not a 3D scene of thousands.
- **Change one word, not the whole film.** With the same version, the same text gives the same film, every time.
- **It runs on your own computer.** One program of 12 MB and ffmpeg. No cloud, no keys. At 640 pixels wide, a second of film takes about a minute on four cores; the pool above in full HD took about three processor hours.
- **The sound is computed too.** Waves, birds, piano: no recordings.

Several machines reachable by `ssh` can share one render with `em render film.em --on a,b,here -o film.mp4`. Only this machine needs ffmpeg; the others send back lossless packed frames, giving the same film byte for byte, and finished pieces stay in `film.mp4.parts/` so an interrupted render can continue.

Best at water, sunlight, mist, glass and lamps. People and animals: not yet.

---

[More films](docs/GALLERY.md) · [Install by hand](docs/START.md) · [The language](docs/LANGUAGE.md) ·
[How it works](docs/HOW.md) · [How real is it?](docs/STATUS.md) · [MIT licence](LICENSE)
