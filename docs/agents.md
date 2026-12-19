# Lookout pour assistants IA et scripts

Trois questions, une ligne JSON en réponse. Pas de fenêtre, pas d’admin, **lecture seule** : rien n’est fermé ni modifié.

```
Lookout.exe --port 5173 --json            qui écoute sur ce port ?
Lookout.exe --pourquoi 1234 --json        d’où vient ce processus ?
Lookout.exe --qui-utilise "C:\x" --json   qui bloque ce fichier ou ce dossier ?
```

Depuis PowerShell, ajouter `| Out-String` : Lookout est une appli à fenêtre, le terminal ne l’attend pas et n’affiche rien sans cela.

| Code | Sens |
|---|---|
| 0 | trouvé |
| 1 | rien : port libre, processus disparu, fichier utilisé par personne |
| 2 | demande invalide (`erreur` dit pourquoi) |
| 3 | rien trouvé, mais la recherche est incomplète |

## Ce que dit la réponse

Un processus est toujours décrit de la même façon :

```json
{"pid":1234,"nom":"node.exe","exe":"C:\\…\\node.exe","commande":"node …\\vite.js","ram_mo":186,"age_s":5400,"suspendu":false,
 "ports_tcp":[{"port":5173,"local":true,"toutes_interfaces":false}],
 "origine":{"source":"terminal","source_nom":"WindowsTerminal.exe","ancetres":[{"pid":1200,"nom":"cmd.exe"}],"orphelin":false,
   "dossier_travail":"C:\\Dev\\site","projet":{"nom":"site","dossier":"C:\\Dev\\site","depot":"C:\\Dev\\site","branche":"main"},"outil":"Vite"},
 "prudence":null}
```

- `source` : `service`, `tache_planifiee`, `demarrage`, `terminal`, `editeur`, `agent_ia`, `docker`, `application`, `bureau`, `parent_disparu` ou `windows`.
- `prudence` : s’il n’est pas `null`, **ne pas arrêter ce processus** sans l’accord de l’utilisateur ; le texte dit pourquoi.
- `toutes_interfaces` : `true` quand le serveur écoute sur 0.0.0.0 ou `::`, donc visible depuis le réseau si le pare-feu le permet.
- `null` veut dire « inconnu » : Windows refuse de lire certains processus sans admin.
- Les secrets évidents de la ligne de commande (`--token`, `--password`, mot de passe dans une adresse) sont remplacés par `***`.

Enveloppes :

- `--port` : `{"v":1,"port":5173,"libre":false,"tcp":[…],"udp":[…]}`
- `--pourquoi` : `{"v":1,"existe":true,"processus":{…}}`
- `--qui-utilise` : `{"v":1,"chemin":"…","dossier":true,"fichiers_examines":812,"complet":true,"processus":[…],"ms":340}`. Chaque processus a en plus `raisons` : `fichier ouvert`, `dossier de travail`. Un dossier est limité à 5 000 fichiers et environ 5 secondes ; au-delà, `complet` vaut `false`.

## English

Three questions, one line of JSON each. No window, no admin rights, **read-only**.

- `--port <n>`: who is listening on this port.
- `--pourquoi <pid>` (“why”): what started this process, its parents, working folder, project, git branch and dev tool.
- `--qui-utilise <path>` (“who is using”): which processes hold a file or folder. Folders are capped at 5,000 files and about 5 seconds; `complet` is `false` when the search was cut short.

Exit codes: 0 found, 1 nothing, 2 invalid request, 3 nothing found but the search was incomplete. If `prudence` is not `null`, do not stop that process without asking the user. In PowerShell, add `| Out-String` so the terminal waits for the answer.
