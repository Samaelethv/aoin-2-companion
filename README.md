# AION 2 Companion

App Windows en Rust (egui) : suivi de builds + DPS meter par capture passive (Npcap).

## Lancer
`AION2-Companion.exe` (recompiler : `build.bat`). Données : `%APPDATA%\aion2-companion\`
(`builds.json`, `settings.json`, `captures\`).

## Onglets
- **Builds** — plusieurs builds par personnage, les 9 onglets d'aion2.run (Synthèse, Arbre de
  compétences, Équipement, Priorités, Stigmas, Passifs, Daevanion, Arcanas, Stats). Relevés de
  progression (PC + écart des stats), dupliquer un build pour tester une variante, export/import JSON.
- **DPS Meter** — combats découpés automatiquement, DPS par compétence ou par cible, courbe des
  dégâts par seconde, « Lier au build » pour garder tes records dans la Synthèse du build.
  « Simuler un combat » remplit des données factices pour tester l'affichage.
- **Capture** — enregistre uniquement les connexions TCP du processus du jeu (flux réassemblés).
  Touche de repère (F8 par défaut) utilisable en jeu.
- **Labo** — recherche un nombre (dégâts vus à l'écran) dans le trafic sous tous les encodages
  courants, et « Analyse auto » qui trouve l'en-tête commun aux paquets de dégâts.

## État du décodage
Le protocole d'AION 2 n'est pas public : `src/protocol.rs` (`Undecoded`) ne produit encore aucun
événement. Une fois l'en-tête trouvé avec le Labo, il suffit d'écrire `feed()` ; le meter, la
capture et la liaison aux builds sont déjà branchés.

## Avertissement
Outil non officiel. Il ne lit que ce que le jeu reçoit et ne touche ni au jeu ni à sa mémoire,
mais NCSoft peut quand même sanctionner un compte qui l'utilise.
