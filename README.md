<p align="center"><img src="assets/icon.png" width="110" alt="Lookout"></p>

<h1 align="center">Lookout</h1>

<p align="center">Formerly Vigie (anciennement Vigie).</p>

<p align="center"><a href="https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe"><b>⬇ Télécharger Lookout.exe</b></a> · <a href="https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe"><b>⬇ Download Lookout.exe</b></a></p>

<p align="center">Part of <a href="https://github.com/Desarrh/copper">Copper</a>, a set of small Windows apps · <a href="https://github.com/Desarrh/copper/blob/main/docs/vigie.md">Lookout page with screenshots</a></p>

<p align="center"><img src="docs/capture.png" width="800" alt="Lookout"><br><sub>Wallpaper: David Revoy, CC BY 4.0, peppercarrot.com</sub></p>

<p align="center">Gestionnaire de tâches Windows ultra léger, en Rust, avec un <b>chasseur de RAM fantôme</b> intégré.<br>
Habillage du socle : thème sombre, clair ou comme Windows, fond d'image et verre réglables (rendu sur le processeur).</p>

<p align="center">Interface en français et en anglais · <a href="#english">English</a></p>

## Lancer

[⬇ Télécharger Lookout.exe](https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe), ou le compiler :

```
cargo build --release
target\release\Lookout.exe      (ou dist\Lookout.exe)
```

Un seul exe (~13 Mo), sans installation. Une seule fenêtre : relancer Lookout ramène celle qui est ouverte. Il se rouvre au même endroit, et peut rester « Toujours devant » (menu ⋯).

## Ce qu'il fait

**Processus** — arbre parent/enfants ou liste à plat, tri par colonne, cellules colorées selon la charge.
Colonnes : statut (App / Fond / Système / Suspendu / Fantôme / Ne répond pas), processeur, mémoire (privée, comme le Gestionnaire Windows),
E/S (lectures et écritures), GPU, mémoire GPU, ports, threads, PID. Un nœud replié affiche le total de son arbre.
Volet de détails : graphiques CPU/RAM du processus, chemin, ligne de commande, parent, ports (cliquer ouvre `http://localhost:port`).
Menu clic droit : basculer vers la fenêtre, fermer proprement, terminer, terminer l'arborescence, suspendre, priorité,
ouvrir l'emplacement (dans l'Explorateur s'il est installé dans `C:\Dev\explorateur`), copier, rechercher en ligne.
Un programme prié de se fermer et toujours là 5 s après : « Terminer » est proposé en bas de la fenêtre.

**Exécuter** — Ctrl+K puis `>` et une commande (`> notepad`). Aussi dans Ctrl+K : redémarrer l'Explorateur, ouvrir le Gestionnaire de Windows quand Lookout le remplace.

**Chasseur de RAM** — affiche « X Go récupérables » et classe les coupables :
serveurs de dev oubliés (node, python, cargo… qui écoutent sur un port), orphelins (terminal fermé), démons de build
(VBCSCompiler, MSBuild, Gradle), apps connues sans fenêtre (Edge en pré-chargement, Widgets, Teams, OneDrive, Adobe…),
arbres lourds et inactifs, VM WSL (`wsl --shutdown`), **Docker** : conteneurs inactifs (`docker stop`) et Docker Desktop
sans conteneur actif (quitte l'app et arrête sa VM). Docker n'est interrogé que s'il tourne, toutes les 20 s. Les cibles **sûres** sont pré-cochées ; « Nettoyer la sélection » montre la liste et demande confirmation.
« Toujours ignorer » ajoute une règle à la liste blanche (`nom.exe` ou `nom.exe | fragment de ligne de commande`).
Un fantôme revenu après un nettoyage dit ce qui le relance (démarrage de Windows, tâche planifiée, service).
Jamais proposés : services, Windows, Lookout et ses parents, Claude Code / Claude, VS Code, Cursor, Steam, Discord.

**Journal** (colonne « Avant de jouer ») — Go récupérés jour par jour sur 7 jours, coupable n°1, détail des dernières actions au survol
(`%APPDATA%\Lookout\journal.jsonl`, 90 jours conservés).

**Démarrage** (Ctrl+4) — apps lancées avec Windows (registre Run utilisateur / machine / 32 bits, dossiers Démarrage),
avec la RAM qu'elles occupent en ce moment ; interrupteur pour les désactiver sans rien désinstaller (même mécanisme que
le Gestionnaire des tâches, les entrées « tous les utilisateurs » demandent l'admin).

**Mettre en veille** (clic droit, ou palette) — vide la RAM d'un processus *sans le fermer* : il continue de tourner et
relit ses pages quand il en a besoin.

**Tuer par port** (V1) — dans la palette Ctrl+K, taper `:3000` : la première commande termine ce qui écoute sur ce
port (Entrée), ou Suppr directement. Fini les « EADDRINUSE ».

**Sieste de projet** (V2) — le volet latéral liste les projets en cours sous `C:\Dev\X` (processus dont l'exe ou la ligne
de commande est dans le dossier). Un clic **endort** tout le projet (processus suspendus et RAM libérée, rien n'est fermé),
un autre le **réveille** instantanément. Jamais touchés : processus avec fenêtre (l'éditeur), Claude Code, Lookout et ses parents.
Aussi dans la palette (« Endormir le projet … »). « Tout réveiller » reprend tout ce que Lookout a suspendu, même après un redémarrage de Lookout.

**Il te manque X Go pour ce jeu** (V3) — Lookout retient le pic de RAM de chaque jeu lancé depuis Steam, Epic, GOG, Riot, EA,
Ubisoft, Xbox… (section « Jeux » du chasseur). Le mode « avant de jouer » affiche pour le dernier jeu « ça passe » ou
« il te manque 1,4 Go » (pic + 10 % de marge − RAM disponible). Clic droit sur le nom du jeu : l'oublier.

**Pourquoi ça tourne ?** — dans le volet de détails : la chaîne des processus parents (cliquables), ce qui l’a lancé (service, tâche planifiée,
démarrage de Windows, terminal, éditeur, agent IA, Docker), le projet, la branche git, l’outil et le dossier de travail.

**Ports** (Ctrl+6) — les serveurs de dev en écoute : projet, outil (Next.js, Vite, Django…), branche, depuis quand, orphelin ou non, et un
avertissement quand un serveur écoute sur 0.0.0.0 (visible depuis le réseau). En dessous, les serveurs **coupés par Lookout** ces 7 derniers jours, avec
« Relancer » : même commande, même dossier, nouveau terminal. Pas restitués : les variables d’environnement de l’ancien terminal, son affichage et
ce que le serveur avait en mémoire. Une commande qui contient un mot de passe ou un jeton n’est jamais gardée.

**Mode efficacité** (clic droit) — comme dans Windows 11, pour un processus, ou « toujours » pour un programme : la règle est appliquée à chaque
lancement tant que Lookout tourne. Jamais sur un processus protégé, un service ou un agent IA.

**Mémoire vidéo** — courbes dédiée et partagée dans Performances, alerte quand la carte est pleine et déborde dans la RAM, pic retenu par jeu et
« il te manque X Go de mémoire vidéo » avant de jouer.

**Regrouper par programme** — une ligne par programme, qui additionne ses processus, comme dans Windows 11. Le choix est à côté de « arbre » et « liste ».

**Boîte noire** (V4) — survoler un graphique de Performances (processeur, mémoire, GPU, disque) montre les 5 coupables de cet
instant ; un clic l'épingle sous les graphiques, même si les processus sont morts depuis.

**Surveillance** (Ctrl+5) — **fuites mémoire** : un processus dont la RAM privée monte sans arrêt depuis des heures
est signalé, regroupé par appli, avec sa courbe, « +X Mo en Y h » et l'action proposée. Une mesure par processus toutes les
3 min (jamais sous 32 Mo), 10 h d'historique au plus, en mémoire seulement ; tendance sur les médianes de 6 tranches : un pic,
un cache qui se stabilise ou des dents de scie ne comptent pas, il faut 2 h d'observation et au moins 200 Mo gagnés.
**Alertes** : quand la RAM totale (90 %) ou le processeur (95 %) dépasse son seuil pendant 3 min, une bande dit qui en est la cause et
propose une action (nettoyer le Chasseur, mettre un projet en pause, fermer l'appli) ; jamais d'action automatique, jamais de
fermeture proposée pour un processus protégé ou système, 30 min avant de ré-alerter, « Ignorer cette appli », silence total pendant
un jeu ou une appli en plein écran (l'alerte est montrée ensuite). Tous les seuils sont réglables dans la vue.

**Performances** — historique CPU, mémoire (engagée, en veille), GPU, disque, réseau ; plus gros consommateurs.

**Mises à jour** — pastille « vX.Y.Z » dans la barre du haut quand une version existe (un clic installe et relance), bloc dans la fenêtre Apparence (vérification une fois par jour, « Rechercher », « Tout mettre à jour » si Lookout vient de Copper). La nouvelle version est essayée : si elle plante, l'ancienne revient. `Vigie.exe` (ancien nom, cible du remplacement du Gestionnaire des tâches) reste une copie exacte de `Lookout.exe`.

**Avant de jouer** (colonne de droite du chasseur, Ctrl+G ; confirmation avant de lancer) — chasse les fantômes sûrs, met en veille les apps en arrière-plan
(navigateur, Spotify… ; ni Discord, ni Steam, ni la fenêtre au premier plan), vide la mémoire en veille (admin), passe en
« Performances élevées » sauf si le plan actif est déjà au maximum (Ultimate…). « Quitter » restaure le plan précédent.
La colonne montre aussi, pour le dernier jeu suivi, le besoin (pic + 10 %) face à la RAM disponible maintenant et après nettoyage.

**Apparence** (menu ⋯ ou Ctrl+K) — thème sombre, clair ou comme Windows, fond d'image (ou glisser une image sur la fenêtre), opacité du verre jusqu'à 0 %, accent.

## Raccourcis

| | |
|---|---|
| Ctrl+K (ou Ctrl+P) | Palette de commandes floue (« jeu », « admin », nom d'un processus…) |
| Taper / Ctrl+F | Recherche floue (accents, initiales, fautes) : nom, description, PID, titre, ligne de commande, `:3000` = qui écoute sur ce port, `cpu>10`, `ram>500` (Mo, ou `2go`), `gpu>5`, `projet:site`. Suggestions (↓), Tab complète, historique |
| Ctrl+1 / 2 / 3 / 4 / 5 / 6 (ou Ctrl+Maj+P / F / G / D) | Processus / Chasseur / Performances / Démarrage / Surveillance / Ports — marche en AZERTY |
| ↑ ↓ PgPréc PgSuiv Début Fin (+Maj) | Naviguer (étendre la sélection) ; ← → replier / déplier |
| Entrée | Basculer vers la fenêtre |
| Suppr / Maj+Suppr | Terminer / terminer l'arborescence |
| Espace | Suspendre / reprendre |
| Ctrl+E, Ctrl+C, Ctrl+Maj+C | Emplacement, copier nom+PID, copier le chemin |
| Ctrl+T, F5, F1 | Arbre/liste, mesurer maintenant, aide |

Ctrl+G, F5 et Ctrl+T se changent dans ⋯ → Raccourcis… (conflits avec les raccourcis globaux des autres applis signalés).

Tant que la souris survole la liste, l'ordre des lignes se fige (on vise sans que ça bouge).

## Ligne de commande (pour le launcher)

```
Lookout.exe --avant-jeu [--json]   sans fenêtre (~1,5 s) : fantômes sûrs, mise en veille des apps en arrière-plan,
                                 cache vidé (si admin), plan d'alimentation ; mémorise les apps endormies
Lookout.exe --apres-jeu [--json]   restaure le plan et réveille les apps endormies (préchargement mémoire) ; ~20 ms
Lookout.exe --pause-projet <dossier>    sans fenêtre ni admin : met en pause le projet (processus suspendus, RAM libérée), comme le bouton
                                 de l'interface ; {"v":1,"pause":N,"libere_mo":M} ; code 0 si <dossier> est un projet (sous le dossier des
                                 projets, C:\Dev par défaut), même avec N=0 ; code 2 sinon
Lookout.exe --reveil-projet <dossier>   l'inverse (reprise + préchargement) ; {"v":1,"reveille":N} ; mêmes codes
Lookout.exe --etat-projets       {"v":1,"projets":[{"dossier":"C:\\Dev\\x","en_pause":false}]} : projets en cours
Lookout.exe --etat-dev             1 ligne JSON (format défini avec Ultimate) : serveurs de dev, Docker, WSL ; ~20–30 ms
Lookout.exe --memoire-jeu <exe|dossier>  JSON : pic de RAM connu du jeu (ou du plus gros exe sous le dossier) et ce qu'il manque (V3)
Lookout.exe --couper-dev [--serveurs] [--docker] [--wsl] [--seulement cle1,cle2] [--json]
                                 arrête tout (ou ce qui est précisé), sans UAC ; résumé d'une ligne (JSON avec --json)
```

Pour un **assistant IA** ou un script ([mode d’emploi](docs/agents.md)), en lecture seule, une ligne JSON :

```
Lookout.exe --port 5173 --json            qui écoute sur ce port ?
Lookout.exe --pourquoi 1234 --json        d’où vient ce processus : parents, service, tâche, terminal, projet, branche git ?
Lookout.exe --qui-utilise "C:\x" --json   qui bloque ce fichier ou ce dossier ?
```

Exemples :

```
--etat-dev   {"v":1,"items":[{"kind":"node","label":"npm run dev (C:\Dev\Launcher)","pids":[1234,1240],"ram_mo":850,
              "ports":[5173],"projet":"C:\Dev\Launcher"},{"kind":"wsl","label":"WSL (vmmemWSL)","pids":[5724],"ram_mo":993,
              "ports":[],"projet":null}],"total_mo":1843,"ms":7.4}
             kind ∈ node | python | docker | wsl | autre ; liste vide si rien ne tourne
--couper-dev 1 serveur coupé, WSL arrêté, 1,02 Go libérés            (code 0 ; « · sauté : … (admin requis) » si besoin)
--apres-jeu --json  {"message":"Mode jeu terminé · 1 app(s) réveillée(s) (142 Mo préchargés)","libere":0,"reveilles":1}
```
Serveur de dev = outil de dev (node, python, cargo…) de ta session qui écoute sur un port TCP, regroupé avec ses enfants.
Jamais touchés : un arbre avec une fenêtre visible (le jeu, un éditeur), l'appelant et ses parents (Ultimate, même lancé
via `npm run tauri dev`), Ultimate.exe, Claude Code, les processus protégés. Docker est arrêté avec `docker desktop stop`
quand c'est possible, sinon ses processus sont terminés. WSL = `vmmemWSL` seulement (les autres VM Hyper-V ne sont pas touchées).
Chaque élément de `--etat-dev` a une clé `cle` (`pid:date-de-création` pour un serveur, `docker`, `wsl`) : `--couper-dev --seulement <clés>` ne coupe que ce qui a été montré à l'utilisateur, et refuse un PID réutilisé entre-temps.
Le résumé texte est aussi écrit dans `%APPDATA%\Lookout\dernier-jeu.txt`.

## Options (menu ⋯)

Langue (automatique selon les formats régionaux de Windows, français ou anglais ; aussi dans la palette Ctrl+K) · Rafraîchissement 0,5 / 1 / 2 / 5 s · GPU par processus on/off · masquer les processus Windows · colonnes ·
confirmation avant de terminer · **Remplacer le Gestionnaire des tâches** (Ctrl+Maj+Échap ouvre Lookout ; clé
`Image File Execution Options\taskmgr.exe` vers une copie dans `%ProgramFiles%\Lookout`, admin demandé une fois : la copie ouvre ensuite toujours le Lookout installé, sans droits admin, même après une mise à jour ; décocher efface la clé et la copie. En cas de souci : `Lookout.exe --set-taskmgr off`) ·
relancer en administrateur.

Réglages et liste blanche : `%APPDATA%\Lookout\settings.json`. Plantages : `%APPDATA%\Lookout\crash.log`.

## Pourquoi c'est léger

- **Une seule lecture noyau** (`NtQuerySystemInformation`) pour tous les processus : CPU, mémoire, E/S, threads, état suspendu —
  comme System Informer. Chemins et lignes de commande lus une fois par processus et mis en cache.
- **Aucun polling inutile** : un thread mesure à l'intervalle choisi puis dort sur un canal ; l'interface ne redessine qu'à réception
  d'une mesure ou d'une action. Fenêtre réduite, ou jeu / vidéo en plein écran sur le même écran → une mesure toutes les 10 s, sans compteurs GPU, disque ni réseau, et aucune image. Fenêtre entièrement couverte : pareil. Sur un autre écran que le jeu, ou quand tu es dans une autre fenêtre : toutes les 2 s.
- **Rendu CPU** (egui + softbuffer, pas de contexte GPU) : pas de ~150 Mo de pilote, et Lookout ne réveille jamais la carte graphique pendant un jeu.
- GPU / disque / réseau via une seule requête PDH. Ports via IP Helper (~0,5 ms).

Mesures (`tools\mesure.ps1`, détail dans [STACK.md](STACK.md) §7) : fenêtre ouverte **~35 Mo** privés et 1 à 2,5 % d'un cœur ; réduite **~13 Mo** et **0,08 %** ; première image en ~0,1 s ; recherche < 1 ms par frappe.
Le coût détaillé s'affiche en survolant « mesure … ms » dans la barre d'état.

## Debug et tests

`VIGIE_CAPTURE=x.png` rend l'interface **entièrement hors écran** (aucune fenêtre, aucun focus, priorité basse) après
quelques mesures, l'enregistre puis quitte. Options : `VIGIE_VIEW=hunter|perf|startup`, `VIGIE_SELECT=nom.exe`,
`VIGIE_PALETTE=1`, `VIGIE_GAME=1`, `VIGIE_BB=1` (boîte noire épinglée), `VIGIE_SIZE=1240x780`, `VIGIE_DUMP=nom.exe` (écrit `x.png.txt`).

`VIGIE_DATA_DIR=dossier` remplace `%APPDATA%\Lookout` (réglages, journal, veille.json) : les tests ne touchent jamais
aux données de l'utilisateur. Règle commune (DIRECTION.md, règle n°0) : un test ne dérange jamais l'utilisateur —
processus jetables, aucune fenêtre visible, aucune entrée simulée, rien sur ses apps ni ses réglages Windows.

## English

Lookout is a very light Windows task manager written in Rust, with a built-in **ghost RAM hunter**: it finds what is using memory for nothing and lets you reclaim it.

**Get it:** [⬇ Download Lookout.exe](https://github.com/Desarrh/lookout/releases/latest/download/Lookout.exe) and run it. One file, nothing to install. The interface follows your Windows regional format (English or French); you can change it in the ⋯ menu or the command palette (Ctrl+K).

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

Lookout renders on the CPU, so it never wakes your graphics card while you play. It uses about 37 MB of RAM with the window open and 13 MB when minimized.

**For AI assistants and scripts:** `--port <n>`, `--pourquoi <pid>` (why is it running), and `--qui-utilise <path>` (who is using it) print one line of read-only JSON. See the [guide](docs/agents.md).

Command-line options for other apps (`--avant-jeu`, `--apres-jeu`, `--etat-dev`, `--couper-dev`) are documented [above](#ligne-de-commande-pour-le-launcher); their output is in French.

Build from source: `cargo build --release`.

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
