# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Lokale Anwendung · { $kind }
installer-phase-metadata = Anwendungsdaten werden gelesen
installer-phase-register = Anwendung wird registriert
installer-progress-copied = { $percent } % kopiert · Installation für Ihr Konto

installer-checking-title = Datei wird geprüft
installer-checking-description = Dateityp und Größe werden gelesen. Die Anwendung wird nicht gestartet.
installer-checking-status = Lokale Datei wird gelesen
installer-checking-detail = Nach der Prüfung können Sie die Installation bestätigen.
installer-checking-secondary = Abbrechen
installer-checking-primary = Prüfung läuft

installer-confirm-title = Anwendung installieren?
installer-confirm-description = Installieren Sie nur Anwendungen aus vertrauenswürdigen Quellen. Die Anwendung wird dabei nicht gestartet.
installer-confirm-status = Für Ihr Konto installieren
installer-confirm-detail = Die Anwendung erscheint im Starter. Netzwerk und Dateien unterliegen den Systemberechtigungen.
installer-confirm-secondary = Abbrechen
installer-confirm-primary = Installieren

installer-replace-title = Anwendung ersetzen?
installer-replace-description = Eine Anwendung mit diesem Dateinamen ist installiert. Bei einem Fehler bleibt die bisherige Version erhalten.
installer-replace-status = Nur diese Anwendung ersetzen
installer-replace-detail = Andere Anwendungen und die heruntergeladene Originaldatei bleiben unverändert.
installer-replace-secondary = Abbrechen
installer-replace-primary = Ersetzen

installer-installing-title = Anwendung wird installiert
installer-installing-description = Eine lokale Kopie wird vorbereitet. Lassen Sie dieses Fenster geöffnet.
installer-installing-status = Anwendungsdatei wird kopiert
installer-installing-secondary = Abbrechen
installer-installing-primary = Installation

installer-success-title = Installation abgeschlossen
installer-success-description = Die Anwendung ist im Starter verfügbar. Die Originaldatei bleibt unverändert.
installer-success-status = Bereit zum Öffnen
installer-success-detail = Die Anwendung verwendet die Berechtigungen des Systems.
installer-success-secondary = Schließen
installer-success-primary = Öffnen

installer-error-title = Installation fehlgeschlagen
installer-error-description = Die bisherige Version bleibt unverändert.
installer-error-status = Datei prüfen und erneut versuchen
installer-error-detail = Die Datei ist ungültig oder unlesbar, oder der Installationsordner ist nicht beschreibbar.
installer-error-secondary = Schließen
installer-error-primary = Erneut versuchen

installer-cancel-confirm-title = Installation abbrechen?
installer-cancel-confirm-description = Diese Installation wird beendet. Die installierte Version bleibt erhalten.
installer-cancel-confirm-status = Installation angehalten
installer-cancel-confirm-detail = Setzen Sie die Installation fort oder brechen Sie ab und entfernen Sie temporäre Dateien.
installer-cancel-confirm-secondary = Fortsetzen
installer-cancel-confirm-primary = Abbrechen

installer-cancelled-title = Installation abgebrochen
installer-cancelled-description = Temporäre Dateien wurden entfernt. Die bisherige Version bleibt unverändert.
installer-cancelled-status = Keine neue Anwendung installiert
installer-cancelled-detail = Versuchen Sie es erneut oder schließen Sie dieses Fenster.
installer-cancelled-secondary = Schließen
installer-cancelled-primary = Erneut versuchen

installer-flatpak-title = Anwendungsinstallation
installer-flatpak-runtime = Laufzeitumgebung
installer-flatpak-permissions = Angeforderte Berechtigungen
installer-flatpak-unknown = Das entfernte Paket legt die Berechtigungen fest.
installer-flatpak-none = Die Vorschau enthält keine Berechtigungen.
installer-flatpak-replace = Dieser Zweig ist installiert. Bestätigen Sie die Aktualisierung.
installer-flatpak-installing = Flatpak und die benötigte Laufzeit werden installiert.
installer-flatpak-resolve = Abhängigkeiten werden ermittelt
installer-flatpak-download = Download läuft
installer-flatpak-deploy = Installation läuft
installer-flatpak-scope = Für Ihr Konto installieren
installer-flatpak-cancel-description = Die Installation läuft möglicherweise bereits. Bestätigen Sie den Abbruch.
installer-flatpak-cancel-detail = Bereits installierte Abhängigkeiten können bestehen bleiben.
installer-flatpak-cancel-status = Installation abbrechen
installer-flatpak-cancelled = Flatpak hat die Installation abgebrochen.
installer-flatpak-cancelled-status = Installation abgebrochen
installer-flatpak-cancelled-detail = Versuchen Sie es erneut oder schließen Sie dieses Fenster.
installer-flatpak-failed = Flatpak konnte die Installation nicht abschließen.
installer-flatpak-error = Details prüfen und erneut versuchen
installer-flatpak-error-detail = Das ausgewählte Paket konnte nicht installiert werden.
installer-flatpak-runtime-success = Die Laufzeitumgebung ist installiert.
installer-perm-network = Netzwerkzugriff
installer-perm-home = Vollzugriff auf den persönlichen Ordner
installer-perm-wayland = Wayland-Anzeige

installer-blocked-title = Installation nicht möglich
installer-blocked-description = Prüfe das Paket und den freien Speicherplatz.
installer-blocked-status = Vor der Installation beheben
installer-blocked-architecture = Falsche Architektur. Paket: { $pkg }. System: { $host }.
installer-blocked-damaged = Paket unvollständig oder beschädigt. Erneut herunterladen.
installer-blocked-space = Zu wenig Speicherplatz. Bitte Speicher freigeben.
