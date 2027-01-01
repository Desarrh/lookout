<p align="center"><img src="assets/icon.png" width="110" alt="Lookout"></p>

<h1 align="center">Lookout</h1>

<p align="center">Formerly Vigie.</p>

<p align="center"><a href="https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe"><b>⬇ Download Lookout.exe</b></a></p>

<p align="center">Part of <a href="https://github.com/Desarrh/copper">Copper</a>, a set of small Windows apps · <a href="https://github.com/Desarrh/copper/blob/main/docs/vigie.md">Lookout page with screenshots</a></p>

<p align="center"><img src="docs/capture.png" width="800" alt="Lookout"><br><sub>Wallpaper: David Revoy, CC BY 4.0, peppercarrot.com</sub></p>

<p align="center">A very light Windows task manager written in Rust, with a built-in <b>ghost RAM hunter</b>:<br>
it finds what is using memory for nothing and lets you reclaim it.</p>

## Download

Get [Lookout.exe](https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe) and run it. One file (about 13 MB), nothing to install. Opening it again brings back the window that is already open.

The interface is in English and French. It follows your Windows regional format; change it in the ⋯ menu or the command palette (Ctrl+K).

## What it does

- **Processes:** tree or flat list with CPU, memory, I/O, GPU, and open ports. End, suspend, or reprioritize from the right-click menu.
- **RAM hunter:** forgotten dev servers, orphaned processes, build daemons, hidden background apps, idle Docker containers, and the WSL VM. Safe targets come pre-checked; nothing is ended until you confirm.
- **Kill by port:** press Ctrl+K, type `:3000`, press Enter. No more `EADDRINUSE`.
- **Project nap:** suspend every process of a project under `C:\Dev` and free its RAM without closing anything, then wake it instantly.
- **Game mode (Ctrl+G):** ends safe ghosts, trims background apps, and switches to the High performance power plan. Exiting restores everything.
- **Before gaming:** for your last game, its peak RAM next to what is available now and after cleanup.
- **Appearance (⋯ menu or Ctrl+K):** dark, light, or match Windows; background image and glass opacity down to 0%.
- **Flight recorder:** hover a performance graph to see the top five processes at that moment.
- **Leaks and alerts (Ctrl+5):** spots a process whose memory keeps climbing for hours (+X MB in Y h, with its curve) and warns when total RAM or CPU stays too high, naming the cause and offering an action. Nothing is ever done automatically, protected processes are never offered for closing, and alerts stay silent while you game.
- **Updates:** a "vX.Y.Z" pill appears in the top bar when a newer version exists (one click installs and restarts); the new version is tried first and the old one comes back if it crashes.
- **Why is it running?** The details pane shows what started a process (service, scheduled task, terminal, editor, AI agent…), its parents, project, git branch, and dev tool.
- **Ports (Ctrl+6):** dev servers with their project, framework, age, orphan status, and a warning when one listens on 0.0.0.0. Servers Lookout ended can be restarted with the same command and folder; the old terminal's environment variables are not restored.
- **Run, wake, forget:** press Ctrl+K and type `> notepad` to run something, restart Explorer, open the Windows Task Manager, or wake everything Lookout suspended. Filter the list with `cpu>10`, `ram>500`, or `project:site`.
- **Efficiency mode:** right-click a process, or save a rule for a program. Never applied to protected processes or AI agents.
- **Video memory:** dedicated and shared graphs, an alert when the card spills into RAM, and "you are X GB short" before you play.
- **Group by program:** one line per program, like Windows 11.
- **Startup apps:** see how much RAM each one uses and turn it off without uninstalling it.

## Shortcuts

| | |
|---|---|
| Ctrl+K (or Ctrl+P) | Fuzzy command palette |
| Type, or Ctrl+F | Fuzzy search: name, description, PID, title, command line, `:3000` = who listens on this port, `cpu>10`, `ram>500` (MB), `gpu>5`, `project:site`. Tab completes |
| Ctrl+1 / 2 / 3 / 4 / 5 / 6 | Processes / Hunter / Performance / Startup / Watch / Ports |
| ↑ ↓ PgUp PgDn Home End (+Shift) | Move (extend the selection); ← → collapse / expand |
| Enter | Switch to the window |
| Delete / Shift+Delete | End / end the process tree |
| Space | Suspend / resume |
| Ctrl+E, Ctrl+C, Ctrl+Shift+C | Location, copy name and PID, copy path |
| Ctrl+T, F5, F1 | Tree / list, measure now, help |

Ctrl+G, F5 and Ctrl+T can be changed in ⋯ → Shortcuts… While the mouse is over the list, rows stop moving, so you can aim.

## Options

In the ⋯ menu: language, refresh every 0.5 to 5 s, GPU per process, hide Windows processes, columns, confirmation before ending, restart as administrator.

**Replace Task Manager**: Ctrl+Shift+Esc opens Lookout. Windows asks for admin rights once; unticking it puts everything back. If anything goes wrong: `Lookout.exe --set-taskmgr off`.

Settings and the ignore list are in `%APPDATA%\Lookout\settings.json`.

## Why it is light

- **One kernel read** for all processes: CPU, memory, I/O, threads, suspended state.
- **No useless work**: when the window is minimized or covered, or a game is full screen, it measures once every 10 s and draws nothing.
- **Drawn by the CPU**: it never wakes your graphics card while you play.

Measured: about 35 MB with the window open and 1 to 2.5% of one core; about 13 MB and 0.08% when minimized. Details in [STACK.md](STACK.md) (in French).

## Command line

Option names and JSON keys are French, because other apps read them.

```
Lookout.exe --avant-jeu [--json]          before a game: ends safe ghosts, trims background apps, sets the power plan
Lookout.exe --apres-jeu [--json]          after the game: puts the power plan back and wakes the apps
Lookout.exe --pause-projet <folder>       suspends a project and frees its RAM
Lookout.exe --reveil-projet <folder>      wakes it
Lookout.exe --etat-projets                lists the running projects
Lookout.exe --etat-dev                    lists dev servers, Docker and WSL
Lookout.exe --memoire-jeu <exe|folder>    known peak RAM of a game, and how much is missing
Lookout.exe --couper-dev [--serveurs] [--docker] [--wsl] [--seulement key1,key2] [--json]
                                          stops all of them, or only the ones you name
```

For an AI assistant or a script, read-only, one line of JSON ([guide](docs/agents.md)):

```
Lookout.exe --port 5173 --json            who listens on this port?
Lookout.exe --pourquoi 1234 --json        where does this process come from?
Lookout.exe --qui-utilise "C:\x" --json   who is using this file or folder?
```

Never touched: a tree with a visible window, the calling program and its parents, Claude Code, protected processes.

## Build from source

`cargo build --release`. [Full documentation in French](README.fr.md).

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).
