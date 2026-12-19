//! User-facing text. Follows the Windows display language unless
//! `general.language` picks one. Languages without a table fall back to
//! English; dates and weekday names always come from Windows' locale data.

use std::sync::atomic::{AtomicU8, Ordering};

use norbanner_config::Language;

pub struct Strings {
    pub launcher_placeholder: &'static str,
    pub no_results: &'static str,
    pub everything: &'static str,
    pub view_list: &'static str,
    pub apps_count: &'static str,
    pub cat_social: &'static str,
    pub cat_productivity: &'static str,
    pub cat_creativity: &'static str,
    pub cat_entertainment: &'static str,
    pub cat_games: &'static str,
    pub cat_development: &'static str,
    pub cat_utilities: &'static str,
    pub cat_other: &'static str,
    pub most_used: &'static str,
    pub search_web: &'static str,
    pub pinned: &'static str,
    pub all_apps: &'static str,
    pub calculator: &'static str,
    pub copy_result: &'static str,
    pub action_calc: &'static str,
    pub action_wallpaper: &'static str,
    pub action_variant: &'static str,
    pub action_dark: &'static str,
    pub action_light: &'static str,
    pub action_lock: &'static str,
    pub action_logout: &'static str,
    pub action_sleep: &'static str,
    pub action_shutdown: &'static str,
    pub action_reboot: &'static str,
    pub action_settings: &'static str,
    pub action_quit: &'static str,
    pub action_calc_desc: &'static str,
    pub action_variant_desc: &'static str,
    pub action_dark_desc: &'static str,
    pub action_light_desc: &'static str,
    pub action_lock_desc: &'static str,
    pub action_logout_desc: &'static str,
    pub action_sleep_desc: &'static str,
    pub action_shutdown_desc: &'static str,
    pub action_reboot_desc: &'static str,
    pub action_settings_desc: &'static str,
    pub action_quit_desc: &'static str,
    pub nothing_playing: &'static str,
    pub os_build: &'static str,
    /// The background apps bubble.
    pub tray_close: &'static str,
    /// The bubble about a newer version.
    pub update_title: &'static str,
    /// The right-click menu of an app in the bar or the launcher.
    pub pin_to_bar: &'static str,
    pub unpin_from_bar: &'static str,
    pub new_window: &'static str,
    pub close_window: &'static str,
    pub close_windows: &'static str,
    /// The bar's right-click menu on empty space.
    pub task_manager: &'static str,
    /// The launcher's menu entry that opens an app as administrator.
    pub run_as_admin: &'static str,
    /// The desktop's widgets.
    pub notes_hint: &'static str,
    pub w_clock: &'static str,
    pub w_music: &'static str,
    pub w_calendar: &'static str,
    pub w_notes: &'static str,
    pub w_system: &'static str,
    pub desk_done: &'static str,
    pub desk_edit: &'static str,
    pub desk_remove: &'static str,
    pub action_desktop: &'static str,
    pub action_desktop_desc: &'static str,
    pub unknown_artist: &'static str,
    pub up_for: &'static str,
    pub cpu: &'static str,
    pub memory: &'static str,
    pub storage: &'static str,
    pub day: &'static str,
    pub days: &'static str,
    pub hour: &'static str,
    pub hours: &'static str,
    pub minute: &'static str,
    pub minutes: &'static str,
}

const EN: Strings = Strings {
    launcher_placeholder: "Search apps and commands",
    no_results: "No results",
    everything: "All",
    view_list: "A–Z list",
    apps_count: "{} apps",
    cat_social: "Internet & social",
    cat_productivity: "Productivity",
    cat_creativity: "Creativity",
    cat_entertainment: "Entertainment",
    cat_games: "Games",
    cat_development: "Development",
    cat_utilities: "Utilities",
    cat_other: "Other",
    most_used: "Most used",
    search_web: "Search the web for “{}”",
    pinned: "Pinned",
    all_apps: "All apps",
    calculator: "Calculator",
    copy_result: "Press Enter to copy",
    action_calc: "Calculator",
    action_wallpaper: "Wallpaper",
    action_variant: "Scheme variant",
    action_dark: "Dark",
    action_light: "Light",
    action_lock: "Lock",
    action_logout: "Sign out",
    action_sleep: "Sleep",
    action_shutdown: "Shut down",
    action_reboot: "Restart",
    action_settings: "Settings",
    action_quit: "Quit shell",
    action_calc_desc: "Do simple maths",
    action_variant_desc: "Change how colours are picked from the wallpaper",
    action_dark_desc: "Use dark colours",
    action_light_desc: "Use light colours",
    action_lock_desc: "Lock the computer",
    action_logout_desc: "End this session",
    action_sleep_desc: "Suspend to memory",
    action_shutdown_desc: "Turn the computer off",
    action_reboot_desc: "Restart the computer",
    action_settings_desc: "Configure the shell",
    action_quit_desc: "Close Norbanner and bring back the taskbar",
    nothing_playing: "Nothing playing",
    os_build: "Build",
    tray_close: "Close",
    update_title: "New version",
    pin_to_bar: "Pin to bar",
    task_manager: "Task Manager",
    run_as_admin: "Run as administrator",
    unpin_from_bar: "Unpin from bar",
    new_window: "New window",
    close_window: "Close window",
    close_windows: "Close all windows",
    notes_hint: "Click to write a note…",
    w_clock: "Clock",
    w_music: "Music",
    w_calendar: "Calendar",
    w_notes: "Notes",
    w_system: "System",
    desk_done: "Done",
    desk_edit: "Edit desktop",
    desk_remove: "Remove widget",
    action_desktop: "Desktop widgets",
    action_desktop_desc: "Add, move and style the widgets on the desktop",
    unknown_artist: "Unknown artist",
    up_for: "Up",
    cpu: "CPU",
    memory: "Memory",
    storage: "Storage",
    day: "day",
    days: "days",
    hour: "hour",
    hours: "hours",
    minute: "minute",
    minutes: "minutes",
};

const ES: Strings = Strings {
    launcher_placeholder: "Buscar aplicaciones y comandos",
    no_results: "Sin resultados",
    everything: "Todo",
    view_list: "Lista A–Z",
    apps_count: "{} apps",
    cat_social: "Internet y social",
    cat_productivity: "Productividad",
    cat_creativity: "Creatividad",
    cat_entertainment: "Entretenimiento",
    cat_games: "Juegos",
    cat_development: "Desarrollo",
    cat_utilities: "Utilidades",
    cat_other: "Otros",
    most_used: "Más usadas",
    search_web: "Buscar «{}» en la web",
    pinned: "Fijadas",
    all_apps: "Todas las apps",
    calculator: "Calculadora",
    copy_result: "Pulsa Intro para copiar",
    action_calc: "Calculadora",
    action_wallpaper: "Fondo de pantalla",
    action_variant: "Variante de esquema",
    action_dark: "Oscuro",
    action_light: "Claro",
    action_lock: "Bloquear",
    action_logout: "Cerrar sesión",
    action_sleep: "Suspender",
    action_shutdown: "Apagar",
    action_reboot: "Reiniciar",
    action_settings: "Configuración",
    action_quit: "Salir de la shell",
    action_calc_desc: "Haz cuentas sencillas",
    action_variant_desc: "Cambia cómo se eligen los colores del fondo",
    action_dark_desc: "Usa colores oscuros",
    action_light_desc: "Usa colores claros",
    action_lock_desc: "Bloquea el equipo",
    action_logout_desc: "Termina esta sesión",
    action_sleep_desc: "Suspende a memoria",
    action_shutdown_desc: "Apaga el equipo",
    action_reboot_desc: "Reinicia el equipo",
    action_settings_desc: "Configura la shell",
    action_quit_desc: "Cierra Norbanner y devuelve la barra de tareas",
    nothing_playing: "No se reproduce nada",
    os_build: "Compilación",
    tray_close: "Cerrar",
    update_title: "Nueva versión",
    pin_to_bar: "Fijar en la barra",
    task_manager: "Administrador de tareas",
    run_as_admin: "Ejecutar como administrador",
    unpin_from_bar: "Desfijar de la barra",
    new_window: "Nueva ventana",
    close_window: "Cerrar ventana",
    close_windows: "Cerrar todas las ventanas",
    notes_hint: "Haz clic para escribir una nota…",
    w_clock: "Reloj",
    w_music: "Música",
    w_calendar: "Calendario",
    w_notes: "Notas",
    w_system: "Sistema",
    desk_done: "Listo",
    desk_edit: "Editar escritorio",
    desk_remove: "Quitar widget",
    action_desktop: "Widgets del escritorio",
    action_desktop_desc: "Añade, mueve y personaliza los widgets del escritorio",
    unknown_artist: "Artista desconocido",
    up_for: "Encendido",
    cpu: "CPU",
    memory: "Memoria",
    storage: "Disco",
    day: "día",
    days: "días",
    hour: "hora",
    hours: "horas",
    minute: "minuto",
    minutes: "minutos",
};

const FR: Strings = Strings {
    launcher_placeholder: "Rechercher des applis et commandes",
    no_results: "Aucun résultat",
    everything: "Tout",
    view_list: "Liste A–Z",
    apps_count: "{} applis",
    cat_social: "Internet et social",
    cat_productivity: "Productivité",
    cat_creativity: "Créativité",
    cat_entertainment: "Divertissement",
    cat_games: "Jeux",
    cat_development: "Développement",
    cat_utilities: "Utilitaires",
    cat_other: "Autres",
    most_used: "Les plus utilisées",
    search_web: "Rechercher « {} » sur le web",
    pinned: "Épinglées",
    all_apps: "Toutes les apps",
    calculator: "Calculatrice",
    copy_result: "Entrée pour copier",
    action_calc: "Calculatrice",
    action_wallpaper: "Fond d'écran",
    action_variant: "Variante du thème",
    action_dark: "Sombre",
    action_light: "Clair",
    action_lock: "Verrouiller",
    action_logout: "Se déconnecter",
    action_sleep: "Veille",
    action_shutdown: "Arrêter",
    action_reboot: "Redémarrer",
    action_settings: "Paramètres",
    action_quit: "Quitter le shell",
    action_calc_desc: "Faire des calculs simples",
    action_variant_desc: "Changer la façon de choisir les couleurs",
    action_dark_desc: "Utiliser des couleurs sombres",
    action_light_desc: "Utiliser des couleurs claires",
    action_lock_desc: "Verrouiller l'ordinateur",
    action_logout_desc: "Fermer cette session",
    action_sleep_desc: "Mettre en veille",
    action_shutdown_desc: "Éteindre l'ordinateur",
    action_reboot_desc: "Redémarrer l'ordinateur",
    action_settings_desc: "Configurer le shell",
    action_quit_desc: "Fermer Norbanner et rendre la barre des tâches",
    nothing_playing: "Aucune lecture",
    os_build: "Build",
    tray_close: "Fermer",
    update_title: "Nouvelle version",
    pin_to_bar: "Épingler à la barre",
    task_manager: "Gestionnaire des tâches",
    run_as_admin: "Exécuter en tant qu'administrateur",
    unpin_from_bar: "Détacher de la barre",
    new_window: "Nouvelle fenêtre",
    close_window: "Fermer la fenêtre",
    close_windows: "Fermer toutes les fenêtres",
    notes_hint: "Cliquez pour écrire une note…",
    w_clock: "Horloge",
    w_music: "Musique",
    w_calendar: "Calendrier",
    w_notes: "Notes",
    w_system: "Système",
    desk_done: "Terminé",
    desk_edit: "Modifier le bureau",
    desk_remove: "Retirer le widget",
    action_desktop: "Widgets du bureau",
    action_desktop_desc: "Ajoutez, déplacez et personnalisez les widgets du bureau",
    unknown_artist: "Artiste inconnu",
    up_for: "Allumé",
    cpu: "CPU",
    memory: "Mémoire",
    storage: "Disque",
    day: "jour",
    days: "jours",
    hour: "heure",
    hours: "heures",
    minute: "minute",
    minutes: "minutes",
};

const PT: Strings = Strings {
    launcher_placeholder: "Pesquisar apps e comandos",
    no_results: "Nenhum resultado",
    everything: "Tudo",
    view_list: "Lista A–Z",
    apps_count: "{} apps",
    cat_social: "Internet e social",
    cat_productivity: "Produtividade",
    cat_creativity: "Criatividade",
    cat_entertainment: "Entretenimento",
    cat_games: "Jogos",
    cat_development: "Desenvolvimento",
    cat_utilities: "Utilitários",
    cat_other: "Outros",
    most_used: "Mais usados",
    search_web: "Pesquisar “{}” na web",
    pinned: "Fixados",
    all_apps: "Todos os apps",
    calculator: "Calculadora",
    copy_result: "Enter para copiar",
    action_calc: "Calculadora",
    action_wallpaper: "Papel de parede",
    action_variant: "Variante do esquema",
    action_dark: "Escuro",
    action_light: "Claro",
    action_lock: "Bloquear",
    action_logout: "Sair",
    action_sleep: "Suspender",
    action_shutdown: "Desligar",
    action_reboot: "Reiniciar",
    action_settings: "Configurações",
    action_quit: "Fechar a shell",
    action_calc_desc: "Faça contas simples",
    action_variant_desc: "Mude como as cores são escolhidas",
    action_dark_desc: "Use cores escuras",
    action_light_desc: "Use cores claras",
    action_lock_desc: "Bloqueie o computador",
    action_logout_desc: "Encerre esta sessão",
    action_sleep_desc: "Suspenda para a memória",
    action_shutdown_desc: "Desligue o computador",
    action_reboot_desc: "Reinicie o computador",
    action_settings_desc: "Configure a shell",
    action_quit_desc: "Feche o Norbanner e devolva a barra de tarefas",
    nothing_playing: "Nada tocando",
    os_build: "Build",
    tray_close: "Fechar",
    update_title: "Nova versão",
    pin_to_bar: "Fixar na barra",
    task_manager: "Gerenciador de tarefas",
    run_as_admin: "Executar como administrador",
    unpin_from_bar: "Desafixar da barra",
    new_window: "Nova janela",
    close_window: "Fechar janela",
    close_windows: "Fechar todas as janelas",
    notes_hint: "Clique para escrever uma nota…",
    w_clock: "Relógio",
    w_music: "Música",
    w_calendar: "Calendário",
    w_notes: "Notas",
    w_system: "Sistema",
    desk_done: "Concluído",
    desk_edit: "Editar área de trabalho",
    desk_remove: "Remover widget",
    action_desktop: "Widgets da área de trabalho",
    action_desktop_desc: "Adicione, mova e personalize os widgets da área de trabalho",
    unknown_artist: "Artista desconhecido",
    up_for: "Ligado",
    cpu: "CPU",
    memory: "Memória",
    storage: "Disco",
    day: "dia",
    days: "dias",
    hour: "hora",
    hours: "horas",
    minute: "minuto",
    minutes: "minutos",
};

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set_language(language: Language) {
    use norbanner_shell::system::{UiLanguage, ui_language};
    let resolved = match language {
        Language::System => match ui_language() {
            UiLanguage::Spanish => 1,
            UiLanguage::French => 2,
            UiLanguage::Portuguese => 3,
            _ => 0,
        },
        Language::Es => 1,
        Language::Fr => 2,
        Language::Pt => 3,
        _ => 0,
    };
    CURRENT.store(resolved, Ordering::Relaxed);
}

pub fn text() -> &'static Strings {
    match CURRENT.load(Ordering::Relaxed) {
        1 => &ES,
        2 => &FR,
        3 => &PT,
        _ => &EN,
    }
}

/// The language the shell speaks: 0 English, 1 Spanish, 2 French, 3
/// Portuguese.
pub fn language() -> u8 {
    CURRENT.load(Ordering::Relaxed)
}

/// Words for the desktop's menus: widget styles, parts, colours,
/// backgrounds and the rest, by key, in the current language. Unknown keys
/// come back as given.
pub fn word(key: &str) -> &str {
    let lang = CURRENT.load(Ordering::Relaxed);
    let row = WORDS.iter().find(|(k, _)| *k == key);
    row.map_or(key, |(_, words)| words[usize::from(lang.min(3))])
}

/// English, Spanish, French, Portuguese.
const WORDS: &[(&str, [&str; 4])] = &[
    (
        "wall_choose_folder",
        [
            "Choose folder…",
            "Elegir carpeta…",
            "Choisir un dossier…",
            "Escolher pasta…",
        ],
    ),
    (
        "wall_folder_is",
        [
            "Your folder: {}",
            "Tu carpeta: {}",
            "Votre dossier : {}",
            "Sua pasta: {}",
        ],
    ),
    (
        "wall_folder_unset",
        [
            "No wallpapers folder chosen: these are your Pictures",
            "Sin carpeta de fondos elegida: se ven tus Imágenes",
            "Aucun dossier de fonds choisi : voici vos Images",
            "Nenhuma pasta escolhida: estas são suas Imagens",
        ],
    ),
    (
        "wall_folder_missing",
        [
            "The folder is not there any more: {}",
            "La carpeta ya no está: {}",
            "Le dossier n'existe plus : {}",
            "A pasta não existe mais: {}",
        ],
    ),
    (
        "wall_folder_empty",
        [
            "No pictures, GIFs or videos in {}",
            "No hay imágenes, GIF ni vídeos en {}",
            "Aucune image, GIF ou vidéo dans {}",
            "Nenhuma imagem, GIF ou vídeo em {}",
        ],
    ),
    (
        "wall_folder_set",
        [
            "Wallpapers folder chosen",
            "Carpeta de fondos elegida",
            "Dossier de fonds choisi",
            "Pasta de papéis de parede escolhida",
        ],
    ),
    (
        "wall_plays",
        [
            "Plays as an animated wallpaper",
            "Se reproduce como fondo animado",
            "Joué comme fond animé",
            "Reproduzido como fundo animado",
        ],
    ),
    (
        "wall_takes_live_off",
        [
            "Applying it takes the animated wallpaper off",
            "Al aplicarlo se quita el fondo animado",
            "L'appliquer retire le fond animé",
            "Aplicar remove o fundo animado",
        ],
    ),
    (
        "wall_took_live_off",
        [
            "The animated wallpaper was taken off.",
            "Se quitó el fondo animado.",
            "Le fond animé a été retiré.",
            "O fundo animado foi removido.",
        ],
    ),
    (
        "wall_live_on",
        [
            "Animated wallpaper on",
            "Fondo animado activado",
            "Fond animé activé",
            "Fundo animado ativado",
        ],
    ),
    (
        "wall_live_on_body",
        [
            "It replaces your still wallpaper until you take it off (right-click the desktop).",
            "Sustituye a tu fondo fijo hasta que lo quites (clic derecho en el escritorio).",
            "Il remplace votre fond fixe jusqu'à ce que vous le retiriez (clic droit sur le bureau).",
            "Substitui seu fundo fixo até você removê-lo (clique direito na área de trabalho).",
        ],
    ),
    (
        "wall_live_off",
        [
            "Animated wallpaper removed",
            "Fondo animado quitado",
            "Fond animé retiré",
            "Fundo animado removido",
        ],
    ),
    (
        "wall_live_off_body",
        [
            "Your usual wallpaper is back.",
            "Vuelve tu fondo de siempre.",
            "Votre fond habituel est de retour.",
            "Seu fundo de sempre voltou.",
        ],
    ),
    (
        "wall_live_failed",
        [
            "The animated wallpaper can't be played",
            "No se puede reproducir el fondo animado",
            "Impossible de lire le fond animé",
            "Não é possível reproduzir o fundo animado",
        ],
    ),
    (
        "wall_live_failed_body",
        [
            "Windows can't decode that file. Install its codec from the Microsoft Store (HEVC, VP9, AV1) or use an H.264 MP4. Your usual wallpaper is back.",
            "Windows no puede leer ese archivo. Instala su códec desde Microsoft Store (HEVC, VP9, AV1) o usa un MP4 H.264. Vuelve tu fondo de siempre.",
            "Windows ne peut pas lire ce fichier. Installez son codec depuis le Microsoft Store (HEVC, VP9, AV1) ou utilisez un MP4 H.264. Votre fond habituel est de retour.",
            "O Windows não consegue ler esse arquivo. Instale o codec na Microsoft Store (HEVC, VP9, AV1) ou use um MP4 H.264. Seu fundo de sempre voltou.",
        ],
    ),
    (
        "wall_live_gone_body",
        [
            "Its file is not there any more. Your usual wallpaper is back.",
            "Su archivo ya no está. Vuelve tu fondo de siempre.",
            "Son fichier n'existe plus. Votre fond habituel est de retour.",
            "O arquivo não existe mais. Seu fundo de sempre voltou.",
        ],
    ),
    (
        "wall_needs_desktop",
        [
            "Videos need Norbanner's desktop on",
            "Los vídeos necesitan el escritorio de Norbanner activado",
            "Les vidéos demandent le bureau de Norbanner",
            "Vídeos precisam da área de trabalho do Norbanner",
        ],
    ),
    (
        "wall_engine_body",
        [
            "Take its wallpaper off, or close it, to use one from here.",
            "Quita su fondo o ciérralo para usar uno de aquí.",
            "Retirez son fond ou fermez-le pour en utiliser un d'ici.",
            "Remova o fundo dele ou feche-o para usar um daqui.",
        ],
    ),
    (
        "wall_engine_took_over",
        [
            "Wallpaper Engine's wallpaper shows now",
            "Ahora se ve el fondo de Wallpaper Engine",
            "Le fond de Wallpaper Engine s'affiche",
            "Agora aparece o fundo do Wallpaper Engine",
        ],
    ),
    (
        "wall_engine_took_over_body",
        [
            "Your animated wallpaper waits, and comes back when it closes.",
            "Tu fondo animado queda en pausa y vuelve al cerrarlo.",
            "Votre fond animé attend et revient à sa fermeture.",
            "Seu fundo animado espera e volta quando ele fechar.",
        ],
    ),
    (
        "wall_unsupported_body",
        [
            "That kind of file can't be a wallpaper.",
            "Ese tipo de archivo no puede ser un fondo.",
            "Ce type de fichier ne peut pas être un fond.",
            "Esse tipo de arquivo não pode ser um fundo.",
        ],
    ),
    (
        "wall_missing_body",
        [
            "The file is not there any more.",
            "El archivo ya no está.",
            "Le fichier n'existe plus.",
            "O arquivo não existe mais.",
        ],
    ),
    (
        "cmd_next_wallpaper",
        [
            "Next wallpaper",
            "Siguiente fondo",
            "Fond suivant",
            "Próximo fundo",
        ],
    ),
    (
        "cmd_next_wallpaper_desc",
        [
            "The next one in your folder",
            "El siguiente de tu carpeta",
            "Le suivant de votre dossier",
            "O próximo da sua pasta",
        ],
    ),
    (
        "cmd_live",
        [
            "Video or GIF as wallpaper…",
            "Vídeo o GIF de fondo…",
            "Vidéo ou GIF en fond…",
            "Vídeo ou GIF de fundo…",
        ],
    ),
    (
        "cmd_live_desc",
        [
            "Choose a file from anywhere",
            "Elige un archivo de donde quieras",
            "Choisissez un fichier n'importe où",
            "Escolha um arquivo de qualquer lugar",
        ],
    ),
    (
        "cmd_still_desc",
        [
            "Back to your still wallpaper",
            "Vuelve a tu fondo fijo",
            "Retour à votre fond fixe",
            "Volta ao seu fundo fixo",
        ],
    ),
    (
        "cmd_walls_desc",
        [
            "Where >wallpaper takes them from",
            "De dónde los saca >wallpaper",
            "D'où >wallpaper les prend",
            "De onde >wallpaper os tira",
        ],
    ),
    (
        "cmd_icons",
        [
            "Desktop icons",
            "Iconos del escritorio",
            "Icônes du bureau",
            "Ícones da área de trabalho",
        ],
    ),
    (
        "cmd_icons_hide",
        ["Hide them", "Ocultarlos", "Les masquer", "Ocultá-los"],
    ),
    (
        "cmd_icons_show",
        ["Show them", "Mostrarlos", "Les afficher", "Mostrá-los"],
    ),
    (
        "cmd_keyboard_desc",
        [
            "Type in another language",
            "Escribe en otro idioma",
            "Écrire dans une autre langue",
            "Escreva em outro idioma",
        ],
    ),
    (
        "cmd_screenshot",
        [
            "Screenshot",
            "Captura de pantalla",
            "Capture d'écran",
            "Captura de tela",
        ],
    ),
    (
        "cmd_screenshot_desc",
        [
            "Pick the part of the screen",
            "Elige la parte de la pantalla",
            "Choisissez la partie de l'écran",
            "Escolha a parte da tela",
        ],
    ),
    (
        "cmd_dashboard",
        ["Dashboard", "Panel", "Tableau de bord", "Painel"],
    ),
    (
        "cmd_dashboard_desc",
        [
            "Music, weather and performance",
            "Música, tiempo y rendimiento",
            "Musique, météo et performances",
            "Música, clima e desempenho",
        ],
    ),
    (
        "cmd_tasks_desc",
        [
            "Windows' running programs",
            "Los programas abiertos en Windows",
            "Les programmes ouverts dans Windows",
            "Os programas abertos no Windows",
        ],
    ),
    (
        "shortcut_taken",
        [
            "Shortcut not available",
            "Atajo no disponible",
            "Raccourci indisponible",
            "Atalho indisponível",
        ],
    ),
    (
        "shortcut_taken_body",
        [
            "{}: another program or Windows uses it. Choose another in Settings.",
            "{}: lo usa otro programa o Windows. Elige otro en Ajustes.",
            "{} : un autre programme ou Windows l'utilise. Choisissez-en un autre dans Réglages.",
            "{}: outro programa ou o Windows o usa. Escolha outro em Ajustes.",
        ],
    ),
    (
        "end_task",
        [
            "End task",
            "Finalizar tarea",
            "Fin de tâche",
            "Finalizar tarefa",
        ],
    ),
    (
        "end_task_body",
        [
            "It closes at once, and what was not saved is lost.",
            "Se cierra al instante y se pierde lo que no se haya guardado.",
            "Il se ferme aussitôt et ce qui n'était pas enregistré est perdu.",
            "Fecha na hora e o que não foi salvo é perdido.",
        ],
    ),
    (
        "end_task_failed",
        [
            "Couldn't end the task",
            "No se pudo finalizar la tarea",
            "Impossible de terminer la tâche",
            "Não foi possível finalizar a tarefa",
        ],
    ),
    (
        "end_task_failed_body",
        [
            "Windows protects it, or it runs as administrator.",
            "Windows la protege o se ejecuta como administrador.",
            "Windows la protège ou elle s'exécute en administrateur.",
            "O Windows a protege ou ela roda como administrador.",
        ],
    ),
    (
        "app_menu",
        [
            "App's menu",
            "Menú de la app",
            "Menu de l'app",
            "Menu do app",
        ],
    ),
    (
        "reset_size",
        [
            "Original size",
            "Tamaño original",
            "Taille d'origine",
            "Tamanho original",
        ],
    ),
    (
        "liquid",
        [
            "Liquid glass",
            "Vidrio líquido",
            "Verre liquide",
            "Vidro líquido",
        ],
    ),
    (
        "beautiful",
        ["Beautiful", "Beautiful", "Beautiful", "Beautiful"],
    ),
    ("karaoke", ["Karaoke", "Karaoke", "Karaoké", "Karaokê"]),
    ("pop", ["Pop", "Pop", "Pop", "Pop"]),
    ("neon", ["Neon", "Neón", "Néon", "Neon"]),
    (
        "typewriter",
        [
            "Typewriter",
            "Máquina de escribir",
            "Machine à écrire",
            "Máquina de escrever",
        ],
    ),
    ("menu_font", ["Font", "Fuente", "Police", "Fonte"]),
    (
        "font_theme",
        [
            "Theme's (Rubik)",
            "La del tema (Rubik)",
            "Celle du thème (Rubik)",
            "A do tema (Rubik)",
        ],
    ),
    ("columns", ["Columns", "Columnas", "Colonnes", "Colunas"]),
    ("lock", ["Lock", "Bloquear", "Verrouiller", "Bloquear"]),
    (
        "unlock",
        ["Unlock", "Desbloquear", "Déverrouiller", "Desbloquear"],
    ),
    (
        "auto_hide",
        [
            "Auto-hide",
            "Autoocultar",
            "Masquer auto",
            "Ocultar automático",
        ],
    ),
    (
        "auto_hide_off",
        [
            "Always show",
            "Mostrar siempre",
            "Toujours afficher",
            "Mostrar sempre",
        ],
    ),
    (
        "columns_auto",
        ["Automatic", "Automáticas", "Automatiques", "Automáticas"],
    ),
    ("collapse", ["Collapse", "Contraer", "Replier", "Recolher"]),
    ("expand", ["Expand", "Expandir", "Déplier", "Expandir"]),
    (
        "place_automatically",
        [
            "Place automatically",
            "Colocar automáticamente",
            "Placer automatiquement",
            "Posicionar automaticamente",
        ],
    ),
    (
        "group_folders",
        ["Folders", "Carpetas", "Dossiers", "Pastas"],
    ),
    ("group_files", ["Files", "Archivos", "Fichiers", "Arquivos"]),
    ("group_system", ["System", "Sistema", "Système", "Sistema"]),
    (
        "organize",
        ["Organize", "Organizar", "Organiser", "Organizar"],
    ),
    (
        "arrange_free",
        [
            "Free (as I place them)",
            "Libre (como los pongo)",
            "Libre (comme je les place)",
            "Livre (como eu coloco)",
        ],
    ),
    (
        "arrange_categories",
        [
            "Group by category",
            "Agrupar por categorías",
            "Grouper par catégorie",
            "Agrupar por categoria",
        ],
    ),
    (
        "sort_name",
        [
            "Sort by name",
            "Ordenar por nombre",
            "Trier par nom",
            "Ordenar por nome",
        ],
    ),
    (
        "sort_type",
        [
            "Sort by type",
            "Ordenar por tipo",
            "Trier par type",
            "Ordenar por tipo",
        ],
    ),
    (
        "move_to_category",
        [
            "Move to category",
            "Mover a categoría",
            "Déplacer vers la catégorie",
            "Mover para categoria",
        ],
    ),
    (
        "guess_category",
        [
            "Automatic category",
            "Categoría automática",
            "Catégorie automatique",
            "Categoria automática",
        ],
    ),
    ("crystal", ["Glass", "Cristal", "Verre", "Vidro"]),
    ("wave", ["Wave", "Onda", "Onde", "Onda"]),
    ("vinyl", ["Vinyl", "Vinilo", "Vinyle", "Vinil"]),
    ("poster", ["Poster", "Póster", "Affiche", "Pôster"]),
    ("pill", ["Pill", "Cápsula", "Pilule", "Cápsula"]),
    ("audio_output", ["Output", "Salida", "Sortie", "Saída"]),
    (
        "session_logout",
        ["Sign out", "Cerrar sesión", "Déconnexion", "Sair"],
    ),
    (
        "shutting_down",
        [
            "Shutting down…",
            "Apagando…",
            "Arrêt en cours…",
            "Desligando…",
        ],
    ),
    (
        "restarting",
        [
            "Restarting…",
            "Reiniciando…",
            "Redémarrage…",
            "Reiniciando…",
        ],
    ),
    (
        "signing_out",
        [
            "Signing out…",
            "Cerrando sesión…",
            "Déconnexion…",
            "Saindo…",
        ],
    ),
    (
        "return_windows",
        [
            "Back to Windows",
            "Volver a Windows",
            "Revenir à Windows",
            "Voltar ao Windows",
        ],
    ),
    (
        "return_windows_desc",
        [
            "Close Norbanner and bring Windows' taskbar back",
            "Cierra Norbanner y devuelve la barra de tareas de Windows",
            "Ferme Norbanner et rend la barre des tâches de Windows",
            "Fecha o Norbanner e devolve a barra de tarefas do Windows",
        ],
    ),
    (
        "return_windows_title",
        [
            "Back to Windows",
            "Volver a Windows",
            "Revenir à Windows",
            "Voltar ao Windows",
        ],
    ),
    (
        "return_windows_body",
        [
            "Norbanner will close, Windows' taskbar will come back and File Explorer will restart.\n\nYou can open Norbanner again from the Start menu whenever you like. Continue?",
            "Norbanner se cerrará, volverá la barra de tareas de Windows y se reiniciará el Explorador de archivos.\n\nPuedes volver a abrir Norbanner desde el menú Inicio cuando quieras. ¿Continuar?",
            "Norbanner va se fermer, la barre des tâches de Windows va revenir et l'Explorateur de fichiers va redémarrer.\n\nVous pourrez rouvrir Norbanner depuis le menu Démarrer quand vous voudrez. Continuer ?",
            "O Norbanner vai fechar, a barra de tarefas do Windows vai voltar e o Explorador de Arquivos vai reiniciar.\n\nVocê pode abrir o Norbanner de novo pelo menu Iniciar quando quiser. Continuar?",
        ],
    ),
    (
        "swap_apps_name",
        [
            "Swap app icons and name",
            "Intercambiar iconos y nombre de la app",
            "Échanger les icônes et le nom de l’app",
            "Trocar ícones e nome do app",
        ],
    ),
    (
        "pin_shortcut",
        [
            "Pin a shortcut…",
            "Anclar un acceso directo…",
            "Épingler un raccourci…",
            "Fixar um atalho…",
        ],
    ),
    (
        "pin_shortcut_title",
        [
            "Choose a program or shortcut to pin to the bar",
            "Elige un programa o acceso directo para anclar a la barra",
            "Choisissez un programme ou un raccourci à épingler",
            "Escolha um programa ou atalho para fixar na barra",
        ],
    ),
    (
        "star_continue",
        ["CONTINUE?", "CONTINUAR?", "CONTINUER ?", "CONTINUAR?"],
    ),
    ("star_yes", ["YES", "SI", "OUI", "SIM"]),
    (
        "live_wallpaper",
        [
            "Animated wallpaper (GIF or video)…",
            "Fondo animado (GIF o vídeo)…",
            "Fond animé (GIF ou vidéo)…",
            "Fundo animado (GIF ou vídeo)…",
        ],
    ),
    (
        "live_wallpaper_off",
        [
            "Remove the animated wallpaper",
            "Quitar el fondo animado",
            "Retirer le fond animé",
            "Remover o fundo animado",
        ],
    ),
    (
        "shelf_empty",
        [
            "Drop files here to keep them at hand, then drag them anywhere",
            "Suelta archivos aquí para tenerlos a mano y arrástralos a donde quieras",
            "Déposez des fichiers ici pour les garder, puis glissez-les où vous voulez",
            "Solte arquivos aqui para tê-los à mão e arraste-os para onde quiser",
        ],
    ),
    (
        "shelf_drop",
        [
            "Let go to keep it here",
            "Suéltalo para guardarlo aquí",
            "Relâchez pour le garder ici",
            "Solte para guardar aqui",
        ],
    ),
    (
        "more_apps",
        ["More apps", "Más apps", "Plus d’apps", "Mais apps"],
    ),
    (
        "move_to_monitor",
        [
            "Move to monitor {}",
            "Mover al monitor {}",
            "Déplacer vers l’écran {}",
            "Mover para o monitor {}",
        ],
    ),
    (
        "bring_here",
        [
            "Bring to this monitor",
            "Traer a este monitor",
            "Amener sur cet écran",
            "Trazer para este monitor",
        ],
    ),
    (
        "folder_empty",
        [
            "Drag apps here from the menu, or right-click an app",
            "Arrastra apps aquí desde el menú, o clic derecho en una app",
            "Glissez des apps ici depuis le menu, ou clic droit sur une app",
            "Arraste apps para cá do menu, ou clique com o botão direito numa app",
        ],
    ),
    (
        "new_folder",
        [
            "New app folder",
            "Nueva carpeta de apps",
            "Nouveau dossier d'apps",
            "Nova pasta de apps",
        ],
    ),
    (
        "new_folder_desc",
        [
            "A folder in the bar for your apps (Games, Office…)",
            "Una carpeta en la barra para tus apps (Juegos, Office…)",
            "Un dossier dans la barre pour vos apps (Jeux, Office…)",
            "Uma pasta na barra para as suas apps (Jogos, Office…)",
        ],
    ),
    (
        "folder_type_name",
        [
            "Type the folder's name",
            "Escribe el nombre de la carpeta",
            "Tapez le nom du dossier",
            "Escreva o nome da pasta",
        ],
    ),
    (
        "folder_create",
        [
            "Create the folder",
            "Crear la carpeta",
            "Créer le dossier",
            "Criar a pasta",
        ],
    ),
    (
        "folder_add",
        ["Add to {}", "Añadir a {}", "Ajouter à {}", "Adicionar a {}"],
    ),
    (
        "folder_remove",
        [
            "Remove from {}",
            "Quitar de {}",
            "Retirer de {}",
            "Remover de {}",
        ],
    ),
    (
        "folder_rename",
        ["Rename", "Renombrar", "Renommer", "Renomear"],
    ),
    (
        "folder_delete",
        [
            "Delete the folder",
            "Eliminar la carpeta",
            "Supprimer le dossier",
            "Excluir a pasta",
        ],
    ),
    ("star_no", ["NO", "NO", "NON", "NAO"]),
    (
        "star_auto",
        ["STARTING IN", "EMPIEZA EN", "DEBUT DANS", "COMECA EM"],
    ),
    (
        "going_to_sleep",
        [
            "Going to sleep…",
            "Entrando en suspensión…",
            "Mise en veille…",
            "Entrando em suspensão…",
        ],
    ),
    (
        "session_lock",
        ["Lock", "Bloquear", "Verrouiller", "Bloquear"],
    ),
    ("cc_capture", ["Capture", "Capturar", "Capture", "Capturar"]),
    ("cc_mute", ["Mute", "Silenciar", "Muet", "Silenciar"]),
    ("cc_unmute", ["Muted", "Silenciado", "Muet", "Silenciado"]),
    (
        "cc_settings",
        ["Settings", "Ajustes", "Réglages", "Ajustes"],
    ),
    ("cc_off", ["Off", "Apagado", "Désactivé", "Desligado"]),
    (
        "cc_unavailable",
        [
            "Not available",
            "No disponible",
            "Indisponible",
            "Indisponível",
        ],
    ),
    (
        "cc_not_connected",
        [
            "Not connected",
            "Sin conexión",
            "Non connecté",
            "Sem conexão",
        ],
    ),
    (
        "cc_no_internet",
        [
            "No internet",
            "Sin internet",
            "Sans internet",
            "Sem internet",
        ],
    ),
    (
        "timer_title",
        ["Timer", "Temporizador", "Minuteur", "Temporizador"],
    ),
    (
        "timer_pick",
        [
            "Choose how many minutes",
            "Elige los minutos",
            "Choisissez la durée (minutes)",
            "Escolha os minutos",
        ],
    ),
    (
        "timer_cancel",
        ["Cancel", "Cancelar", "Annuler", "Cancelar"],
    ),
    (
        "timer_done",
        [
            "Time is up",
            "Se acabó el tiempo",
            "Temps écoulé",
            "O tempo acabou",
        ],
    ),
    (
        "session_shutdown",
        ["Shut down", "Apagar", "Éteindre", "Desligar"],
    ),
    (
        "session_sleep",
        ["Sleep", "Suspender", "Veille", "Suspender"],
    ),
    (
        "session_restart",
        ["Restart", "Reiniciar", "Redémarrer", "Reiniciar"],
    ),
    ("audio_input", ["Input", "Entrada", "Entrée", "Entrada"]),
    (
        "spatial_sound",
        [
            "Spatial sound",
            "Sonido espacial",
            "Son spatial",
            "Som espacial",
        ],
    ),
    (
        "mic_test",
        [
            "Test microphone",
            "Probar micrófono",
            "Tester le micro",
            "Testar microfone",
        ],
    ),
    (
        "mic_testing",
        [
            "Speak to test",
            "Habla para probar",
            "Parlez pour tester",
            "Fale para testar",
        ],
    ),
    (
        "volume_mixer",
        [
            "Volume mixer",
            "Mezclador de volumen",
            "Mélangeur de volume",
            "Mixer de volume",
        ],
    ),
    (
        "sync_layouts",
        [
            "Copy this layout to the other screen setups",
            "Copiar este diseño a las otras pantallas",
            "Copier cette disposition aux autres écrans",
            "Copiar este layout para as outras telas",
        ],
    ),
    (
        "bt_looking",
        ["Looking…", "Buscando…", "Recherche…", "Procurando…"],
    ),
    (
        "bt_no_adapter",
        [
            "No Bluetooth on this computer",
            "Este equipo no tiene Bluetooth",
            "Pas de Bluetooth sur cet ordinateur",
            "Este computador não tem Bluetooth",
        ],
    ),
    (
        "bt_off",
        [
            "Bluetooth is off",
            "El Bluetooth está apagado",
            "Le Bluetooth est désactivé",
            "O Bluetooth está desligado",
        ],
    ),
    (
        "bt_none",
        [
            "No devices. Search to find some nearby.",
            "No hay dispositivos. Busca para encontrar los de cerca.",
            "Aucun appareil. Lancez une recherche à proximité.",
            "Nenhum dispositivo. Pesquise para encontrar os próximos.",
        ],
    ),
    (
        "bt_my_devices",
        [
            "My devices",
            "Mis dispositivos",
            "Mes appareils",
            "Meus dispositivos",
        ],
    ),
    ("bt_nearby", ["Nearby", "Cerca", "À proximité", "Por perto"]),
    (
        "bt_searching",
        [
            "Searching for devices…",
            "Buscando dispositivos…",
            "Recherche d'appareils…",
            "Procurando dispositivos…",
        ],
    ),
    (
        "bt_settings",
        [
            "Bluetooth settings",
            "Configuración de Bluetooth",
            "Paramètres Bluetooth",
            "Configurações de Bluetooth",
        ],
    ),
    ("bt_audio", ["Audio", "Audio", "Audio", "Áudio"]),
    ("bt_keyboard", ["Keyboard", "Teclado", "Clavier", "Teclado"]),
    ("bt_mouse", ["Mouse", "Ratón", "Souris", "Mouse"]),
    ("bt_gamepad", ["Controller", "Mando", "Manette", "Controle"]),
    ("bt_phone", ["Phone", "Teléfono", "Téléphone", "Telefone"]),
    (
        "bt_computer",
        ["Computer", "Ordenador", "Ordinateur", "Computador"],
    ),
    ("bt_watch", ["Watch", "Reloj", "Montre", "Relógio"]),
    (
        "bt_device",
        ["Device", "Dispositivo", "Appareil", "Dispositivo"],
    ),
    (
        "bt_connected",
        ["Connected", "Conectado", "Connecté", "Conectado"],
    ),
    ("bt_paired", ["Paired", "Vinculado", "Associé", "Pareado"]),
    (
        "bt_working",
        ["One moment…", "Un momento…", "Un instant…", "Um momento…"],
    ),
    ("bt_pair", ["Pair", "Vincular", "Associer", "Parear"]),
    (
        "bt_unpair",
        ["Remove", "Desvincular", "Dissocier", "Remover"],
    ),
    (
        "bt_wakes",
        [
            "It connects by itself when it is on and nearby.",
            "Se conecta solo cuando está encendido y cerca.",
            "Il se connecte seul quand il est allumé et à proximité.",
            "Conecta-se sozinho quando está ligado e por perto.",
        ],
    ),
    (
        "bt_pair_failed",
        [
            "Could not pair",
            "No se pudo vincular",
            "Association impossible",
            "Não foi possível parear",
        ],
    ),
    (
        "bt_unpair_failed",
        [
            "Could not remove it",
            "No se pudo desvincular",
            "Dissociation impossible",
            "Não foi possível remover",
        ],
    ),
    (
        "bt_switch_failed",
        [
            "It did not answer: is it on and nearby?",
            "No respondió: ¿está encendido y cerca?",
            "Pas de réponse : est-il allumé et à proximité ?",
            "Não respondeu: está ligado e por perto?",
        ],
    ),
    (
        "wifi_scanning",
        [
            "Looking for networks…",
            "Buscando redes…",
            "Recherche de réseaux…",
            "Procurando redes…",
        ],
    ),
    (
        "wifi_no_adapter",
        [
            "No Wi-Fi adapter",
            "No hay adaptador Wi-Fi",
            "Aucun adaptateur Wi-Fi",
            "Nenhum adaptador Wi-Fi",
        ],
    ),
    (
        "wifi_off",
        [
            "Wi-Fi is off",
            "El Wi-Fi está apagado",
            "Le Wi-Fi est désactivé",
            "O Wi-Fi está desligado",
        ],
    ),
    (
        "wifi_none",
        [
            "No networks nearby",
            "No hay redes cerca",
            "Aucun réseau à proximité",
            "Nenhuma rede por perto",
        ],
    ),
    (
        "wifi_location",
        [
            "Windows hides the networks from desktop apps while location is off for them.",
            "Windows oculta las redes a las apps de escritorio mientras la ubicación esté apagada para ellas.",
            "Windows masque les réseaux aux applications de bureau tant que la localisation leur est désactivée.",
            "O Windows oculta as redes dos apps da área de trabalho enquanto a localização estiver desligada para eles.",
        ],
    ),
    (
        "wifi_open_location",
        [
            "Location settings",
            "Ajustes de ubicación",
            "Paramètres de localisation",
            "Configurações de localização",
        ],
    ),
    (
        "wifi_connected",
        ["Connected", "Conectado", "Connecté", "Conectado"],
    ),
    ("wifi_saved", ["Saved", "Guardada", "Enregistré", "Salva"]),
    (
        "wifi_secured",
        ["Secured", "Protegida", "Sécurisé", "Protegida"],
    ),
    ("wifi_open_network", ["Open", "Abierta", "Ouvert", "Aberta"]),
    (
        "wifi_connect",
        ["Connect", "Conectar", "Se connecter", "Conectar"],
    ),
    (
        "wifi_disconnect",
        ["Disconnect", "Desconectar", "Se déconnecter", "Desconectar"],
    ),
    ("wifi_forget", ["Forget", "Olvidar", "Oublier", "Esquecer"]),
    (
        "wifi_password",
        ["Password", "Contraseña", "Mot de passe", "Senha"],
    ),
    (
        "wifi_joining",
        ["Connecting…", "Conectando…", "Connexion…", "Conectando…"],
    ),
    (
        "wifi_wrong",
        [
            "Wrong password",
            "Contraseña incorrecta",
            "Mot de passe incorrect",
            "Senha incorreta",
        ],
    ),
    (
        "wifi_failed",
        [
            "Could not connect",
            "No se pudo conectar",
            "Connexion impossible",
            "Não foi possível conectar",
        ],
    ),
    (
        "wifi_unavailable",
        [
            "The network is out of range",
            "La red ya no está al alcance",
            "Le réseau est hors de portée",
            "A rede está fora de alcance",
        ],
    ),
    (
        "wifi_settings",
        [
            "Network settings",
            "Configuración de red",
            "Paramètres réseau",
            "Configurações de rede",
        ],
    ),
    (
        "keyboard_title",
        [
            "Keyboard language",
            "Idioma del teclado",
            "Langue du clavier",
            "Idioma do teclado",
        ],
    ),
    (
        "keyboard_settings",
        [
            "Add or remove languages",
            "Añadir o quitar idiomas",
            "Ajouter ou retirer des langues",
            "Adicionar ou remover idiomas",
        ],
    ),
    (
        "battery_title",
        ["Battery", "Batería", "Batterie", "Bateria"],
    ),
    (
        "battery_charging",
        ["Charging", "Cargando", "En charge", "Carregando"],
    ),
    (
        "battery_on_battery",
        ["On battery", "Con batería", "Sur batterie", "Na bateria"],
    ),
    (
        "battery_saver",
        [
            "Energy saver",
            "Ahorro de energía",
            "Économiseur d’énergie",
            "Economia de energia",
        ],
    ),
    (
        "battery_saver_off",
        [
            "Energy saver off",
            "Ahorro de energía desactivado",
            "Économiseur d’énergie désactivé",
            "Economia de energia desativada",
        ],
    ),
    (
        "battery_settings",
        [
            "Power settings",
            "Configuración de energía",
            "Paramètres d’alimentation",
            "Configurações de energia",
        ],
    ),
    (
        "weather_clear",
        ["Clear sky", "Despejado", "Ciel dégagé", "Céu limpo"],
    ),
    (
        "weather_partly_cloudy",
        [
            "Partly cloudy",
            "Parcialmente nublado",
            "Partiellement nuageux",
            "Parcialmente nublado",
        ],
    ),
    (
        "weather_cloudy",
        ["Cloudy", "Nublado", "Nuageux", "Nublado"],
    ),
    ("weather_fog", ["Foggy", "Niebla", "Brouillard", "Neblina"]),
    ("weather_rain", ["Rain", "Lluvia", "Pluie", "Chuva"]),
    ("weather_snow", ["Snow", "Nieve", "Neige", "Neve"]),
    (
        "weather_thunder",
        ["Thunderstorm", "Tormenta", "Orage", "Tempestade"],
    ),
    (
        "weather_feels_like",
        ["Feels like", "Sensación", "Ressenti", "Sensação"],
    ),
    (
        "weather_humidity",
        ["Humidity", "Humedad", "Humidité", "Umidade"],
    ),
    ("weather_wind", ["Wind", "Viento", "Vent", "Vento"]),
    (
        "weather_rain_chance",
        [
            "Chance of rain",
            "Prob. de lluvia",
            "Risque de pluie",
            "Chance de chuva",
        ],
    ),
    (
        "weather_sunrise",
        ["Sunrise", "Amanecer", "Lever du soleil", "Nascer do sol"],
    ),
    (
        "weather_sunset",
        ["Sunset", "Atardecer", "Coucher du soleil", "Pôr do sol"],
    ),
    (
        "weather_next_hours",
        [
            "Next hours",
            "Próximas horas",
            "Prochaines heures",
            "Próximas horas",
        ],
    ),
    (
        "weather_forecast",
        [
            "7-day forecast",
            "Pronóstico de 7 días",
            "Prévisions à 7 jours",
            "Previsão de 7 dias",
        ],
    ),
    (
        "weather_retry",
        ["Try again", "Reintentar", "Réessayer", "Tentar de novo"],
    ),
    ("tab_weather", ["Weather", "Tiempo", "Météo", "Tempo"]),
    ("workspace", ["Workspace", "Espacio", "Espace", "Espaço"]),
    (
        "weather_loading",
        [
            "Finding the weather…",
            "Buscando el tiempo…",
            "Recherche de la météo…",
            "Buscando o tempo…",
        ],
    ),
    (
        "mixer_empty",
        [
            "No app is playing sound",
            "Ninguna app tiene sonido",
            "Aucune application ne joue de son",
            "Nenhum app está com som",
        ],
    ),
    (
        "mixer_apps",
        ["apps", "aplicaciones", "applications", "aplicativos"],
    ),
    (
        "mixer_one_app",
        ["app", "aplicación", "application", "aplicativo"],
    ),
    (
        "sound_settings",
        [
            "Sound settings",
            "Configuración de sonido",
            "Paramètres du son",
            "Configurações de som",
        ],
    ),
    ("spectrum", ["Spectrum", "Espectro", "Spectre", "Espectro"]),
    (
        "flip",
        ["Flip", "Flip (tarjetas)", "Flip (cartes)", "Flip (cartões)"],
    ),
    ("words", ["Words", "Palabras", "Mots", "Palavras"]),
    (
        "dots",
        ["LED dots", "Puntos LED", "Points LED", "Pontos LED"],
    ),
    ("orbit", ["Orbit", "Órbita", "Orbite", "Órbita"]),
    (
        "gradient",
        [
            "Big gradient",
            "Degradado grande",
            "Grand dégradé",
            "Degradê grande",
        ],
    ),
    ("lcd", ["Retro LCD", "LCD retro", "LCD rétro", "LCD retrô"]),
    ("outline", ["Outline", "Contorno", "Contour", "Contorno"]),
    (
        "depth",
        ["Depth", "Profundidad", "Profondeur", "Profundidade"],
    ),
    (
        "plug_charging",
        ["Charging", "Cargando", "En charge", "Carregando"],
    ),
    (
        "plug_connected",
        ["Connected", "Conectado", "Branché", "Conectado"],
    ),
    (
        "plug_unplugged",
        ["Unplugged", "Desconectado", "Débranché", "Desconectado"],
    ),
    (
        "menu_tilt_x",
        [
            "Horizontal tilt",
            "Inclinación horizontal",
            "Inclinaison horizontale",
            "Inclinação horizontal",
        ],
    ),
    (
        "menu_tilt_y",
        [
            "Vertical tilt",
            "Inclinación vertical",
            "Inclinaison verticale",
            "Inclinação vertical",
        ],
    ),
    (
        "tilt_top",
        ["Top closer", "Arriba cerca", "Haut proche", "Topo perto"],
    ),
    (
        "tilt_top_strong",
        [
            "Top closer (strong)",
            "Arriba cerca (fuerte)",
            "Haut proche (fort)",
            "Topo perto (forte)",
        ],
    ),
    (
        "tilt_bottom",
        ["Bottom closer", "Abajo cerca", "Bas proche", "Base perto"],
    ),
    (
        "tilt_bottom_strong",
        [
            "Bottom closer (strong)",
            "Abajo cerca (fuerte)",
            "Bas proche (fort)",
            "Base perto (forte)",
        ],
    ),
    (
        "color_theme",
        ["From the theme", "Del tema", "Du thème", "Do tema"],
    ),
    (
        "color_light",
        ["Brightness", "Brillo", "Luminosité", "Brilho"],
    ),
    (
        "tilt_x",
        ["Horizontal", "Horizontal", "Horizontale", "Horizontal"],
    ),
    ("tilt_y", ["Vertical", "Vertical", "Verticale", "Vertical"]),
    (
        "date_free",
        [
            "Move the date",
            "Mover la fecha",
            "Déplacer la date",
            "Mover a data",
        ],
    ),
    (
        "depth_moving",
        [
            "Needs a still wallpaper: yours moves.",
            "Necesita un fondo fijo: el tuyo se mueve.",
            "Il faut un fond d'écran fixe : le vôtre bouge.",
            "Precisa de um fundo parado: o seu se move.",
        ],
    ),
    (
        "depth_missing",
        [
            "There is no wallpaper picture to look at.",
            "No hay una imagen de fondo que mirar.",
            "Il n'y a pas d'image de fond à regarder.",
            "Não há uma imagem de fundo para olhar.",
        ],
    ),
    (
        "depth_wait",
        [
            "Looking for the figure in your wallpaper…",
            "Buscando la figura de tu fondo…",
            "Recherche du sujet de votre fond…",
            "Procurando a figura do seu fundo…",
        ],
    ),
    (
        "depth_none",
        [
            "No clear figure in this wallpaper. Try another one.",
            "Este fondo no tiene una figura clara. Prueba con otro.",
            "Pas de sujet net dans ce fond. Essayez-en un autre.",
            "Este fundo não tem uma figura clara. Tente outro.",
        ],
    ),
    (
        "depth_apart",
        [
            "Drag the clock over the figure to see it.",
            "Arrastra el reloj sobre la figura para notarlo.",
            "Faites glisser l'horloge sur le sujet pour le voir.",
            "Arraste o relógio sobre a figura para notar.",
        ],
    ),
    ("huge", ["Huge", "Enorme", "Énorme", "Enorme"]),
    (
        "update_now",
        [
            "Update now",
            "Actualizar ahora",
            "Mettre à jour",
            "Atualizar agora",
        ],
    ),
    (
        "update_later",
        ["Later", "Más tarde", "Plus tard", "Mais tarde"],
    ),
    (
        "update_downloading",
        [
            "Downloading…",
            "Descargando…",
            "Téléchargement…",
            "Baixando…",
        ],
    ),
    (
        "update_installing",
        ["Installing…", "Instalando…", "Installation…", "Instalando…"],
    ),
    (
        "update_failed",
        [
            "Could not update",
            "No se pudo actualizar",
            "Échec de la mise à jour",
            "Não foi possível atualizar",
        ],
    ),
    (
        "update_retry",
        ["Try again", "Reintentar", "Réessayer", "Tentar de novo"],
    ),
    (
        "update_done",
        [
            "Updated to",
            "Actualizado a",
            "Mis à jour vers",
            "Atualizado para",
        ],
    ),
    ("update_ok", ["OK", "Aceptar", "OK", "OK"]),
    (
        "notes_folder",
        [
            "Open notes folder",
            "Abrir carpeta de notas",
            "Ouvrir le dossier des notes",
            "Abrir pasta de notas",
        ],
    ),
    (
        "notes_none",
        [
            "No other notes yet",
            "Aún no hay otras notas",
            "Pas encore d'autres notes",
            "Ainda não há outras notas",
        ],
    ),
    ("drip", ["Drip", "Goteo", "Gouttes", "Gotejamento"]),
    (
        "drip_rate",
        [
            "Drip rhythm",
            "Ritmo de goteo",
            "Rythme des gouttes",
            "Ritmo do gotejamento",
        ],
    ),
    ("drip_slow", ["Slow", "Lento", "Lent", "Lento"]),
    ("drip_normal", ["Normal", "Normal", "Normal", "Normal"]),
    ("drip_fast", ["Fast", "Rápido", "Rapide", "Rápido"]),
    ("record", ["Record", "Disco", "Disque", "Disco"]),
    ("front", ["Front", "Portada", "Couverture", "Capa"]),
    ("list", ["List", "Lista", "Liste", "Lista"]),
    ("sticky", ["Sticky", "Pósit", "Post-it", "Post-it"]),
    ("terminal", ["Terminal", "Terminal", "Terminal", "Terminal"]),
    ("summary", ["Summary", "Resumen", "Résumé", "Resumo"]),
    ("chart", ["Chart", "Gráfico", "Graphique", "Gráfico"]),
    (
        "tokens_today",
        [
            "tokens today",
            "tokens hoy",
            "tokens aujourd'hui",
            "tokens hoje",
        ],
    ),
    ("last_5h", ["5 h", "5 h", "5 h", "5 h"]),
    ("week", ["7 days", "7 días", "7 jours", "7 dias"]),
    ("reading", ["Reading…", "Leyendo…", "Lecture…", "Lendo…"]),
    (
        "no_claude",
        [
            "No Claude Code logs on this computer",
            "No hay registros de Claude Code en este equipo",
            "Aucun journal Claude Code sur cet ordinateur",
            "Nenhum registro do Claude Code neste computador",
        ],
    ),
    ("digital", ["Digital", "Digital", "Numérique", "Digital"]),
    ("analog", ["Analog", "Analógico", "Analogique", "Analógico"]),
    ("stacked", ["Stacked", "Apilado", "Empilé", "Empilhado"]),
    ("card", ["Card", "Tarjeta", "Carte", "Cartão"]),
    ("cover", ["Cover", "Carátula", "Pochette", "Capa"]),
    ("minimal", ["Minimal", "Mínimo", "Minimal", "Mínimo"]),
    ("lines", ["Lines", "Líneas", "Lignes", "Linhas"]),
    (
        "single",
        ["One line", "Una línea", "Une ligne", "Uma linha"],
    ),
    ("month", ["Month", "Mes", "Mois", "Mês"]),
    ("paper", ["Paper", "Papel", "Papier", "Papel"]),
    ("rings", ["Rings", "Anillos", "Anneaux", "Anéis"]),
    ("bars", ["Bars", "Barras", "Barres", "Barras"]),
    ("circle", ["Circle", "Círculo", "Cercle", "Círculo"]),
    (
        "liquid_glass",
        [
            "Liquid glass",
            "Cristal líquido",
            "Verre liquide",
            "Vidro líquido",
        ],
    ),
    (
        "liquid_glass_desc",
        [
            "The whole shell as clear glass, in the light or dark mode",
            "Todo Norbanner como un cristal transparente, en modo claro u oscuro",
            "Tout Norbanner en verre transparent, en mode clair ou sombre",
            "Todo o Norbanner como vidro transparente, no modo claro ou escuro",
        ],
    ),
    (
        "neon_frame",
        ["Neon frame", "Marco neón", "Cadre néon", "Moldura neon"],
    ),
    (
        "neon_turn_off",
        [
            "Turn off the neon light around the windows",
            "Apagar la luz neón alrededor de las ventanas",
            "Éteindre la lumière néon autour des fenêtres",
            "Desligar a luz neon em volta das janelas",
        ],
    ),
    (
        "neon_turn_on",
        [
            "Turn on the neon light around the windows",
            "Encender la luz neón alrededor de las ventanas",
            "Allumer la lumière néon autour des fenêtres",
            "Ligar a luz neon em volta das janelas",
        ],
    ),
    (
        "neon_on",
        [
            "Neon frame on",
            "Marco neón activado",
            "Cadre néon activé",
            "Moldura neon ativada",
        ],
    ),
    (
        "neon_off",
        [
            "Neon frame off",
            "Marco neón desactivado",
            "Cadre néon désactivé",
            "Moldura neon desativada",
        ],
    ),
    ("wall_current", ["Current", "Actual", "Actuel", "Atual"]),
    (
        "wall_applying",
        [
            "Applying wallpaper…",
            "Aplicando fondo…",
            "Application du fond…",
            "Aplicando papel de parede…",
        ],
    ),
    (
        "wall_applied",
        [
            "Wallpaper applied",
            "Fondo aplicado",
            "Fond appliqué",
            "Papel de parede aplicado",
        ],
    ),
    (
        "wall_failed",
        [
            "Couldn't set the wallpaper",
            "No se pudo aplicar el fondo",
            "Impossible d'appliquer le fond",
            "Não foi possível aplicar o papel de parede",
        ],
    ),
    (
        "wall_engine",
        [
            "Wallpaper Engine controls the wallpaper",
            "Wallpaper Engine controla el fondo",
            "Wallpaper Engine gère le fond",
            "O Wallpaper Engine controla o papel de parede",
        ],
    ),
    ("cmd_done", ["Done", "Listo", "Terminé", "Pronto"]),
    ("fluid", ["Fluid", "Fluido", "Fluide", "Fluido"]),
    ("pulse", ["Pulse", "Pulso", "Pulsation", "Pulso"]),
    (
        "visualizer",
        ["Visualizer", "Visualizador", "Visualiseur", "Visualizador"],
    ),
    ("date", ["Date", "Fecha", "Date", "Data"]),
    ("seconds", ["Seconds", "Segundos", "Secondes", "Segundos"]),
    ("title", ["Title", "Título", "Titre", "Título"]),
    ("artist", ["Artist", "Artista", "Artiste", "Artista"]),
    (
        "progress",
        [
            "Progress bar",
            "Barra de progreso",
            "Barre de progression",
            "Barra de progresso",
        ],
    ),
    ("time", ["Time", "Tiempo", "Durée", "Tempo"]),
    (
        "controls",
        ["Controls", "Controles", "Commandes", "Controles"],
    ),
    ("lyrics", ["Lyrics", "Letra", "Paroles", "Letra"]),
    ("primary", ["Primary", "Primario", "Primaire", "Primária"]),
    (
        "secondary",
        ["Secondary", "Secundario", "Secondaire", "Secundária"],
    ),
    (
        "tertiary",
        ["Tertiary", "Terciario", "Tertiaire", "Terciária"],
    ),
    ("glass", ["Glass", "Vidrio", "Verre", "Vidro"]),
    ("frosted", ["Frosted", "Escarchado", "Givré", "Gelado"]),
    ("dark", ["Dark", "Oscuro", "Sombre", "Escuro"]),
    ("background", ["Background", "Fondo", "Fond", "Fundo"]),
    ("solid", ["Solid", "Sólido", "Plein", "Sólido"]),
    ("none", ["None", "Ninguno", "Aucun", "Nenhum"]),
    ("menu_style", ["Style", "Estilo", "Style", "Estilo"]),
    ("menu_show", ["Show", "Mostrar", "Afficher", "Mostrar"]),
    ("menu_color", ["Colour", "Color", "Couleur", "Cor"]),
    (
        "menu_background",
        ["Background", "Fondo", "Arrière-plan", "Fundo"],
    ),
    (
        "menu_tilt",
        [
            "3D tilt",
            "Inclinación 3D",
            "Inclinaison 3D",
            "Inclinação 3D",
        ],
    ),
    ("tilt_none", ["Flat", "Plano", "Plat", "Plano"]),
    (
        "tilt_left",
        [
            "Left side closer",
            "Lado izquierdo cerca",
            "Côté gauche proche",
            "Lado esquerdo perto",
        ],
    ),
    (
        "tilt_left_strong",
        [
            "Left side closer (strong)",
            "Lado izquierdo cerca (fuerte)",
            "Côté gauche proche (fort)",
            "Lado esquerdo perto (forte)",
        ],
    ),
    (
        "tilt_right",
        [
            "Right side closer",
            "Lado derecho cerca",
            "Côté droit proche",
            "Lado direito perto",
        ],
    ),
    (
        "tilt_right_strong",
        [
            "Right side closer (strong)",
            "Lado derecho cerca (fuerte)",
            "Côté droit proche (fort)",
            "Lado direito perto (forte)",
        ],
    ),
    (
        "add_widget",
        [
            "Add widget",
            "Añadir widget",
            "Ajouter un widget",
            "Adicionar widget",
        ],
    ),
    ("open", ["Open", "Abrir", "Ouvrir", "Abrir"]),
    (
        "reveal",
        [
            "Show in folder",
            "Mostrar en la carpeta",
            "Afficher dans le dossier",
            "Mostrar na pasta",
        ],
    ),
    ("delete", ["Delete", "Eliminar", "Supprimer", "Excluir"]),
    (
        "refresh",
        ["Refresh", "Actualizar", "Actualiser", "Atualizar"],
    ),
    (
        "open_desktop_folder",
        [
            "Open Desktop folder",
            "Abrir la carpeta Escritorio",
            "Ouvrir le dossier Bureau",
            "Abrir a pasta Área de Trabalho",
        ],
    ),
    (
        "wallpapers",
        [
            "Change wallpaper",
            "Cambiar fondo de pantalla",
            "Changer le fond d'écran",
            "Mudar papel de parede",
        ],
    ),
    (
        "norbanner_settings",
        [
            "Norbanner settings",
            "Ajustes de Norbanner",
            "Paramètres de Norbanner",
            "Configurações do Norbanner",
        ],
    ),
    (
        "show_icons",
        [
            "Show desktop icons",
            "Mostrar iconos del escritorio",
            "Afficher les icônes du bureau",
            "Mostrar ícones da área de trabalho",
        ],
    ),
    (
        "nothing_lyrics",
        [
            "No lyrics for this song",
            "Esta canción no tiene letra",
            "Pas de paroles pour ce titre",
            "Sem letra para esta música",
        ],
    ),
    (
        "lyrics_source",
        [
            "Lyrics source",
            "Servidor de la letra",
            "Source des paroles",
            "Fonte da letra",
        ],
    ),
    (
        "lyrics_auto",
        [
            "Automatic ({})",
            "Automática ({})",
            "Automatique ({})",
            "Automática ({})",
        ],
    ),
    (
        "lyrics_by_word",
        [
            "{} · word by word",
            "{} · palabra por palabra",
            "{} · mot à mot",
            "{} · palavra por palavra",
        ],
    ),
    (
        "lyrics_by_line",
        [
            "{} · line by line",
            "{} · línea por línea",
            "{} · ligne par ligne",
            "{} · linha por linha",
        ],
    ),
    (
        "lyrics_again",
        [
            "Look it up again",
            "Buscar otra vez",
            "Chercher à nouveau",
            "Procurar de novo",
        ],
    ),
    (
        "power_confirm_cancel",
        ["Cancel", "Cancelar", "Annuler", "Cancelar"],
    ),
    (
        "power_confirm_shutdown_title",
        [
            "Shut down the computer?",
            "¿Apagar el equipo?",
            "Éteindre l'ordinateur ?",
            "Desligar o computador?",
        ],
    ),
    (
        "power_confirm_shutdown_body",
        [
            "All apps will close and the computer will turn off.",
            "Se cerrarán todas las aplicaciones y el equipo se apagará.",
            "Toutes les applications seront fermées et l'ordinateur s'éteindra.",
            "Todos os aplicativos serão fechados e o computador será desligado.",
        ],
    ),
    (
        "power_confirm_restart_title",
        [
            "Restart the computer?",
            "¿Reiniciar el equipo?",
            "Redémarrer l'ordinateur ?",
            "Reiniciar o computador?",
        ],
    ),
    (
        "power_confirm_restart_body",
        [
            "All apps will close and the computer will restart.",
            "Se cerrarán todas las aplicaciones y el equipo se reiniciará.",
            "Toutes les applications seront fermées et l'ordinateur redémarrera.",
            "Todos os aplicativos serão fechados e o computador será reiniciado.",
        ],
    ),
];
