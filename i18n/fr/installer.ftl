# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Application locale · { $kind }
installer-phase-metadata = Lecture des informations
installer-phase-register = Enregistrement de l’application
installer-progress-copied = { $percent }% copié · Installation pour votre compte

installer-checking-title = Vérification du fichier
installer-checking-description = Lecture du type et de la taille. L’application ne sera pas lancée.
installer-checking-status = Lecture du fichier local
installer-checking-detail = Vous pourrez confirmer après la vérification.
installer-checking-secondary = Annuler
installer-checking-primary = Vérification

installer-confirm-title = Installer cette application ?
installer-confirm-description = Installez uniquement des applications de sources fiables. L’installation ne lance pas l’application.
installer-confirm-status = Installer pour votre compte
installer-confirm-detail = L’application sera dans le lanceur. Le réseau et les fichiers restent soumis aux autorisations du système.
installer-confirm-secondary = Annuler
installer-confirm-primary = Installer

installer-replace-title = Remplacer l’application ?
installer-replace-description = Une application porte déjà ce nom de fichier. En cas d’échec, la version actuelle sera conservée.
installer-replace-status = Remplacer uniquement cette application
installer-replace-detail = Les autres applications et le fichier téléchargé restent inchangés.
installer-replace-secondary = Annuler
installer-replace-primary = Remplacer

installer-installing-title = Installation en cours
installer-installing-description = Préparation d’une copie locale. Gardez cette fenêtre ouverte.
installer-installing-status = Copie de l’application
installer-installing-secondary = Annuler
installer-installing-primary = Installation

installer-success-title = Installation terminée
installer-success-description = L’application est dans le lanceur. Le fichier téléchargé reste inchangé.
installer-success-status = Prête à être ouverte
installer-success-detail = L’application suivra les autorisations du système.
installer-success-secondary = Fermer
installer-success-primary = Ouvrir

installer-error-title = Échec de l’installation
installer-error-description = L’installation n’a pas abouti. La version précédente reste inchangée.
installer-error-status = Vérifiez le fichier et réessayez
installer-error-detail = Le fichier est invalide ou illisible, ou le dossier n’est pas accessible en écriture.
installer-error-secondary = Fermer
installer-error-primary = Réessayer

installer-cancel-confirm-title = Annuler l’installation ?
installer-cancel-confirm-description = Cette installation sera arrêtée. La version installée sera conservée.
installer-cancel-confirm-status = Installation en pause
installer-cancel-confirm-detail = Continuez ou annulez pour supprimer les fichiers temporaires.
installer-cancel-confirm-secondary = Continuer
installer-cancel-confirm-primary = Annuler

installer-cancelled-title = Installation annulée
installer-cancelled-description = Les fichiers temporaires ont été supprimés. La version précédente reste inchangée.
installer-cancelled-status = Aucune application installée
installer-cancelled-detail = Vous pouvez réessayer ou fermer cette fenêtre.
installer-cancelled-secondary = Fermer
installer-cancelled-primary = Réessayer

installer-flatpak-title = Installation d’application
installer-flatpak-runtime = Environnement
installer-flatpak-permissions = Autorisations demandées
installer-flatpak-unknown = Le paquet distant définit les autorisations.
installer-flatpak-none = L’aperçu ne liste aucune autorisation.
installer-flatpak-replace = Cette branche est installée. Confirmez pour la mettre à jour.
installer-flatpak-installing = Installation du Flatpak et de son environnement.
installer-flatpak-resolve = Résolution des dépendances
installer-flatpak-download = Téléchargement
installer-flatpak-deploy = Déploiement
installer-flatpak-scope = Installer pour votre compte
installer-flatpak-cancel-description = Le déploiement peut être en cours. Confirmez pour demander son arrêt.
installer-flatpak-cancel-detail = Les dépendances déjà installées peuvent rester.
installer-flatpak-cancel-status = Annuler l’installation
installer-flatpak-cancelled = Flatpak a arrêté cette installation.
installer-flatpak-cancelled-status = Installation arrêtée
installer-flatpak-cancelled-detail = Réessayez ou fermez cette fenêtre.
installer-flatpak-failed = Flatpak n’a pas terminé l’installation.
installer-flatpak-error = Vérifiez les détails et réessayez
installer-flatpak-error-detail = Impossible d’installer le paquet sélectionné.
installer-flatpak-runtime-success = L’environnement est installé.
installer-perm-network = Accès au réseau
installer-perm-home = Accès complet au dossier personnel
installer-perm-wayland = Affichage Wayland

installer-blocked-title = Installation impossible
installer-blocked-description = Vérifiez la compatibilité du paquet et l’espace libre.
installer-blocked-status = Problèmes à résoudre avant l’installation
installer-blocked-architecture = Architecture incompatible. Paquet : { $pkg }. Système : { $host }.
installer-blocked-damaged = Paquet incomplet ou endommagé. Téléchargez-le à nouveau.
installer-blocked-space = Espace disque insuffisant. Libérez de l’espace et réessayez.
