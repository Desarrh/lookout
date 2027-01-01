# Lookout for AI assistants and scripts

[Français](agents.fr.md)

Three questions, one line of JSON each. No window, no admin rights, **read-only**: nothing is closed or changed.

```
Lookout.exe --port 5173 --json            who listens on this port?
Lookout.exe --pourquoi 1234 --json        where does this process come from?
Lookout.exe --qui-utilise "C:\x" --json   who is using this file or folder?
```

In PowerShell, add `| Out-String`: Lookout is a windowed app, so without it the terminal does not wait and shows nothing.

| Code | Meaning |
|---|---|
| 0 | found |
| 1 | nothing: free port, process gone, file used by nobody |
| 2 | invalid request (`erreur` says why) |
| 3 | nothing found, but the search was incomplete |

## What the answer says

Option names and JSON keys are French. A process is always described the same way:

```json
{"pid":1234,"nom":"node.exe","exe":"C:\\…\\node.exe","commande":"node …\\vite.js","ram_mo":186,"age_s":5400,"suspendu":false,
 "ports_tcp":[{"port":5173,"local":true,"toutes_interfaces":false}],
 "origine":{"source":"terminal","source_nom":"WindowsTerminal.exe","ancetres":[{"pid":1200,"nom":"cmd.exe"}],"orphelin":false,
   "dossier_travail":"C:\\Dev\\site","projet":{"nom":"site","dossier":"C:\\Dev\\site","depot":"C:\\Dev\\site","branche":"main"},"outil":"Vite"},
 "prudence":null}
```

- `source` (what started it): `service`, `tache_planifiee` (scheduled task), `demarrage` (Windows startup), `terminal`, `editeur` (editor), `agent_ia` (AI agent), `docker`, `application`, `bureau` (desktop), `parent_disparu` (parent gone) or `windows`.
- `prudence` (caution): if it is not `null`, **do not stop this process** without asking the user; the text says why.
- `toutes_interfaces`: `true` when the server listens on 0.0.0.0 or `::`, so it is visible from the network if the firewall allows it.
- `null` means "unknown": Windows refuses to let some processes be read without admin rights.
- Obvious secrets in the command line (`--token`, `--password`, a password in an address) are replaced with `***`.

Envelopes:

- `--port`: `{"v":1,"port":5173,"libre":false,"tcp":[…],"udp":[…]}` (`libre` = free)
- `--pourquoi`: `{"v":1,"existe":true,"processus":{…}}`
- `--qui-utilise`: `{"v":1,"chemin":"…","dossier":true,"fichiers_examines":812,"complet":true,"processus":[…],"ms":340}`. Each process also has `raisons` (reasons): `fichier ouvert` (open file), `dossier de travail` (working folder). A folder is limited to 5,000 files and about 5 seconds; beyond that, `complet` is `false`.
