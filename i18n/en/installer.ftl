# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Local app · { $kind }
installer-phase-metadata = Reading app information
installer-phase-register = Registering app
installer-progress-copied = { $percent }% copied · Installing for your account

installer-checking-title = Checking file
installer-checking-description = Reading the file type and size. The app will not run.
installer-checking-status = Reading local file
installer-checking-detail = You can confirm installation after this check.
installer-checking-secondary = Cancel
installer-checking-primary = Checking

installer-confirm-title = Install this app?
installer-confirm-description = Only install apps from sources you trust. Installation will not start the app.
installer-confirm-status = Install for your account
installer-confirm-detail = The app joins the launcher. Network and file access stay under system permissions.
installer-confirm-secondary = Cancel
installer-confirm-primary = Install

installer-replace-title = Replace installed app?
installer-replace-description = An app with this filename is installed. A failed replacement keeps the current version.
installer-replace-status = Replace this app only
installer-replace-detail = Other installed apps and the original download stay unchanged.
installer-replace-secondary = Cancel
installer-replace-primary = Replace

installer-installing-title = Installing app
installer-installing-description = Preparing a local copy. Keep this window open.
installer-installing-status = Copying app file
installer-installing-secondary = Cancel
installer-installing-primary = Installing

installer-success-title = Installation complete
installer-success-description = The app is in the launcher. The original download is unchanged.
installer-success-status = Ready to open
installer-success-detail = The app will run under system permission policies.
installer-success-secondary = Close
installer-success-primary = Open app

installer-error-title = Installation failed
installer-error-description = Installation could not finish. The previous version is unchanged.
installer-error-status = Check the file and retry
installer-error-detail = The file is invalid or unreadable, or the install folder cannot be written.
installer-error-secondary = Close
installer-error-primary = Retry

installer-cancel-confirm-title = Cancel installation?
installer-cancel-confirm-description = This installation will stop. The installed version will stay unchanged.
installer-cancel-confirm-status = Installation paused
installer-cancel-confirm-detail = Continue installing, or cancel and clean up temporary files.
installer-cancel-confirm-secondary = Continue
installer-cancel-confirm-primary = Cancel install

installer-cancelled-title = Installation cancelled
installer-cancelled-description = Temporary files were removed. The previous version is unchanged.
installer-cancelled-status = No new app installed
installer-cancelled-detail = You can try again or close this window.
installer-cancelled-secondary = Close
installer-cancelled-primary = Try again

installer-flatpak-title = App Installer
installer-flatpak-runtime = Runtime
installer-flatpak-permissions = Requested permissions
installer-flatpak-unknown = Permissions are set by the remote package.
installer-flatpak-none = This preview lists no permissions.
installer-flatpak-replace = This app and branch are installed. Confirm to update your installation.
installer-flatpak-installing = Installing the Flatpak and its required runtime.
installer-flatpak-resolve = Resolving dependencies
installer-flatpak-download = Downloading
installer-flatpak-deploy = Deploying
installer-flatpak-scope = Install for your account
installer-flatpak-cancel-description = The app may be deploying. Confirm to ask Flatpak to stop.
installer-flatpak-cancel-detail = Dependencies that have already installed may remain.
installer-flatpak-cancel-status = Cancel installation
installer-flatpak-cancelled = Flatpak stopped this installation.
installer-flatpak-cancelled-status = Installation stopped
installer-flatpak-cancelled-detail = Try again or close this window.
installer-flatpak-failed = Flatpak could not finish the installation.
installer-flatpak-error = Check the details and retry
installer-flatpak-error-detail = The selected package could not be installed.
installer-flatpak-runtime-success = The runtime is installed.
installer-perm-network = Network access
installer-perm-home = Full access to your home folder
installer-perm-wayland = Wayland display

installer-blocked-title = Cannot install this app
installer-blocked-description = Use a complete package for this computer and check free disk space.
installer-blocked-status = Resolve these issues before installing
installer-blocked-architecture = Incompatible architecture. Package: { $pkg }. Computer: { $host }.
installer-blocked-damaged = Incomplete or damaged package. Download it again.
installer-blocked-space = Not enough disk space. Free up space and try again.
