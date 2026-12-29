<p align="center"><img src="docs/titel.png" alt="Einbahn: drei Fenster mit Sanduhr, ohne VPN, beim Laden und fertig"></p>

# Einbahn

Kleine Torrent-App für den Mac, geschrieben in Rust. Sie **lädt nur herunter**, sendet nie Dateiinhalte und spricht **nur durch ein VPN**.

- **Sanduhr statt Zahlenwüste:** Der Sand zeigt den Fortschritt, die helle Linie darin die Geschwindigkeit, darunter steht die Restzeit.
- **VPN immer im Blick:** Der Lichtring ist grün mit sichtbarer IP-Adresse, Land und Flagge. Ohne VPN ist er rot und alles hält an.
- **Läuft von selbst weiter,** sobald das VPN wieder da ist.
- **Passender VPN-Knopf:** öffnet die installierte VPN-App, bei mehreren mit Auswahl.
- **Dateien auswählen:** Bei Torrents mit mehreren Dateien entscheidest du vorher, was geladen wird.

<p align="center"><img src="docs/drehen.gif" width="320" alt="Die Sanduhr dreht sich beim Start eines Downloads"></p>

![Die vier Zustände: bereit, lädt, kein VPN, fertig](docs/zustaende.png)

*Die Bilder zeigen eine Testumgebung, die IP-Adresse darin ist ein Beispiel.*

## Benutzen
1. VPN einschalten. Einbahn bringt kein eigenes VPN mit.
2. `Einbahn.app` öffnen und eine Torrent-Datei hineinziehen oder anklicken und auswählen.
3. Fertige Dateien liegen im Ordner „Downloads“. Den Ordner kannst du unten rechts ändern.

Lade nur Inhalte, die du laden darfst.

## Bauen
Du brauchst einen Mac mit Rust und den Xcode Command Line Tools:

```sh
bash mac/bauen.sh
open dist/Einbahn.app
```

## Was garantiert ist
- **0 Byte Dateien hochgeladen.** Das Programm hat keine Funktion, die Datei-Inhalte sendet (`src/wire.rs`, `Out`), bietet
  nichts an und öffnet keinen Port. Anfragen („schick mir Stück 5“) gehen technisch bedingt raus, rund 0,1 % der Downloadmenge.
- **Nichts am VPN vorbei.** Jeder Socket wird an das Tunnel-Interface gebunden (`src/vpn.rs`). Ohne Tunnel gibt es keine Verbindung,
  auch keine DNS-Abfrage. IPv6 wird nicht benutzt.

## Was nicht geht
- Der VPN-Anbieter kennt die echte IP-Adresse. Andere Torrent-Nutzer und Tracker sehen nur die des VPNs.
- Weil nichts zurückgegeben wird, sind Torrents mit wenigen vollständigen Anbietern langsam. Private Tracker sperren so etwas.
- Nur Teilnehmer mit normalen TCP-Verbindungen (kein uTP, keine erzwungene Protokoll-Verschlüsselung, keine reinen v2-Torrents).

## Prüfen
`cargo test --lib` und, auf Linux als root mit python3-libtorrent, tcpdump und strace, `tests/netz/pruefen.sh`:
echter Schwarm in einem abgeschotteten Netz, VPN-Abbruch mitten im Download, Mitschnitt aller Pakete.

## Verwendetes
- Schrift: Inter (SIL Open Font License, `assets/Inter-LICENSE.txt`)
- Flaggen: flag-icons (MIT, `assets/flag-icons-LICENSE.txt`)
- IP-Adresse und Land fragt die App jede Minute bei Cloudflare ab, nur durch den Tunnel.
