# Aurora application installer messages (AppImage and Flatpak).

installer-eyebrow = Aplicación local · { $kind }
installer-phase-metadata = Leyendo datos de la aplicación
installer-phase-register = Registrando aplicación
installer-progress-copied = { $percent }% copiado · Instalando para tu cuenta

installer-checking-title = Verificando archivo
installer-checking-description = Leyendo el tipo y el tamaño. La aplicación no se iniciará.
installer-checking-status = Leyendo archivo local
installer-checking-detail = Podrás confirmar la instalación tras la verificación.
installer-checking-secondary = Cancelar
installer-checking-primary = Verificando

installer-confirm-title = ¿Instalar esta aplicación?
installer-confirm-description = Instala solo aplicaciones de fuentes fiables. La instalación no inicia la aplicación.
installer-confirm-status = Instalar para tu cuenta
installer-confirm-detail = La aplicación estará en el lanzador. La red y los archivos siguen los permisos del sistema.
installer-confirm-secondary = Cancelar
installer-confirm-primary = Instalar

installer-replace-title = ¿Reemplazar la aplicación?
installer-replace-description = Ya hay una aplicación con este nombre de archivo. Si falla, se conservará la versión actual.
installer-replace-status = Reemplazar solo esta aplicación
installer-replace-detail = Las demás aplicaciones y el archivo original no se modificarán.
installer-replace-secondary = Cancelar
installer-replace-primary = Reemplazar

installer-installing-title = Instalando aplicación
installer-installing-description = Preparando una copia local. Mantén esta ventana abierta.
installer-installing-status = Copiando la aplicación
installer-installing-secondary = Cancelar
installer-installing-primary = Instalando

installer-success-title = Instalación completada
installer-success-description = La aplicación está en el lanzador. El archivo original no se ha modificado.
installer-success-status = Lista para abrir
installer-success-detail = La aplicación seguirá los permisos del sistema.
installer-success-secondary = Cerrar
installer-success-primary = Abrir aplicación

installer-error-title = Error de instalación
installer-error-description = No se pudo completar. La versión anterior no se ha modificado.
installer-error-status = Revisa el archivo y reintenta
installer-error-detail = El archivo no es válido o legible, o no se puede escribir en la carpeta de instalación.
installer-error-secondary = Cerrar
installer-error-primary = Reintentar

installer-cancel-confirm-title = ¿Cancelar la instalación?
installer-cancel-confirm-description = Esta instalación se detendrá. La versión instalada se conservará.
installer-cancel-confirm-status = Instalación en pausa
installer-cancel-confirm-detail = Continúa o cancela para eliminar los archivos temporales.
installer-cancel-confirm-secondary = Continuar
installer-cancel-confirm-primary = Cancelar instal.

installer-cancelled-title = Instalación cancelada
installer-cancelled-description = Se eliminaron los archivos temporales. La versión anterior no se ha modificado.
installer-cancelled-status = Ninguna aplicación nueva instalada
installer-cancelled-detail = Puedes reintentar o cerrar esta ventana.
installer-cancelled-secondary = Cerrar
installer-cancelled-primary = Reintentar

installer-flatpak-title = Instalación de aplicaciones
installer-flatpak-runtime = Entorno
installer-flatpak-permissions = Permisos solicitados
installer-flatpak-unknown = El paquete remoto define los permisos.
installer-flatpak-none = La vista previa no enumera permisos.
installer-flatpak-replace = Esta rama ya está instalada. Confirma para actualizarla.
installer-flatpak-installing = Instalando el Flatpak y el entorno requerido.
installer-flatpak-resolve = Resolviendo dependencias
installer-flatpak-download = Descargando
installer-flatpak-deploy = Desplegando
installer-flatpak-scope = Instalar para tu cuenta
installer-flatpak-cancel-description = El despliegue puede estar en curso. Confirma para solicitar su detención.
installer-flatpak-cancel-detail = Las dependencias ya instaladas pueden permanecer.
installer-flatpak-cancel-status = Cancelar la instalación
installer-flatpak-cancelled = Flatpak ha detenido la instalación.
installer-flatpak-cancelled-status = Instalación detenida
installer-flatpak-cancelled-detail = Reintenta o cierra esta ventana.
installer-flatpak-failed = Flatpak no pudo terminar la instalación.
installer-flatpak-error = Revisa los detalles y reintenta
installer-flatpak-error-detail = No se pudo instalar el paquete seleccionado.
installer-flatpak-runtime-success = El entorno ya está instalado.
installer-perm-network = Acceso a la red
installer-perm-home = Acceso completo a la carpeta personal
installer-perm-wayland = Pantalla Wayland

installer-blocked-title = No se puede instalar
installer-blocked-description = Comprueba la compatibilidad del paquete y el espacio libre.
installer-blocked-status = Resuelve estos problemas antes de instalar
installer-blocked-architecture = Arquitectura incompatible. Paquete: { $pkg }. Sistema: { $host }.
installer-blocked-damaged = Paquete incompleto o dañado. Vuelve a descargarlo.
installer-blocked-space = Espacio insuficiente. Libera espacio y vuelve a intentarlo.
