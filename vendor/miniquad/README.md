# miniquad für LANCenter

Kopie von [miniquad](https://github.com/not-fl3/miniquad) 0.4.11 mit reparierter Ablage von Dateien
im Fenster. Eingebunden über `[patch.crates-io]` in der `Cargo.toml` des Projekts. Beispiele,
Dokumentation und was nur Android und Browser brauchen, fehlen hier.

Geändert ist, was mit abgelegten Dateien zu tun hat, dazu eine Rechnung ohne Wirkung in
`set_window_position`, vor der der Compiler unter Windows warnte:

- **Alle Systeme:** Gemeldet werden nur die Pfade. Das Original liest jede Datei sofort ganz in den
  Speicher, das Fenster steht so lange, und Ordner fallen weg. `dropped_file_bytes` liefert deshalb
  nichts mehr.
- **Windows:** Das Original meldet abgelegte Dateien nie an das Programm und stürzt bei einem
  Ordner ab. Lange Pfade kommen jetzt vollständig an, und der Speicher wird wieder freigegeben.
- **Linux:** Verstanden wird auch `text/uri-list`, was jeder Dateimanager anbietet, statt nur
  `UTF8_STRING`. Unter X11 erfährt der Dateimanager, dass das Ablegen beendet ist.

Beim Wechsel auf eine neuere Version diese Änderungen übernehmen oder die Kopie entfernen, falls
das Original sie nicht mehr braucht.
