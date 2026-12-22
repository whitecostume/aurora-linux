# Shared terms and common labels — English (en)

-brand-name = Aurora
-term-dnd = Do Not Disturb
-term-workspace = Workspace

common-ok = OK
common-cancel = Cancel
common-close = Close
common-ai-confirm = Allow and run
common-dnd = { -term-dnd }
common-workspace-title = { -term-workspace } { $index }
common-app-count = { $count ->
    [one] { $count } app
   *[other] { $count } apps
}

# ---- L2 shared catalogue ----

common-error-line = { $prefix }: { $error }
group-personal = PERSONAL
group-system = SYSTEM
group-connection = CONNECTIVITY
group-security = SECURITY
group-about = ABOUT
page-appearance-label = Appearance
page-wallpaper-label = Wallpaper
page-lock-label = Lock Screen
page-display-label = Display
page-pointer-label = Pointer
page-sound-label = Sound
page-power-label = Power
page-updates-label = Updates
page-network-label = Network
page-bluetooth-label = Bluetooth
page-permissions-label = Permissions
page-defaults-label = Default Apps
page-about-label = About
page-language-label = Language
ime-unavailable = Input method not responding. Switched to direct input.
today = Today
on = On
off = Off
switcher-cancel = Cancel
ai-suggestion-archive = Tidy Downloads
    .chip = Tidy Downloads
ai-suggestion-display = Second display
    .chip = Second display
ai-suggestion-screenshot = Screenshot
    .chip = Screenshot
ai-suggestion-summarize = Summarize folder
    .chip = Summarize folder
ai-suggestion-duplicates = Find duplicates
    .chip = Find duplicates
ai-suggestion-organize = Organize by type
    .chip = Organize by type
locked = Locked
lock-no-player = No player is playing
page-drivers-label = Drivers
page-startup-label = Startup Apps
page-storage-label = Storage
page-printers-label = Printers
page-accounts-label = Accounts
page-accessibility-label = Accessibility
calendar-empty = No events for this day
files-column-name = Name
files-column-size = Size
files-open = Open
files-open-folder = Open Folder
files-cancel = Cancel

# ---- L4 date & relative-time templates ----

date-weekday-short-1 = Mon
date-weekday-short-2 = Tue
date-weekday-short-3 = Wed
date-weekday-short-4 = Thu
date-weekday-short-5 = Fri
date-weekday-short-6 = Sat
date-weekday-short-7 = Sun
date-weekday-long-1 = Monday
date-weekday-long-2 = Tuesday
date-weekday-long-3 = Wednesday
date-weekday-long-4 = Thursday
date-weekday-long-5 = Friday
date-weekday-long-6 = Saturday
date-weekday-long-7 = Sunday
date-weekday-lock-1 = Monday
date-weekday-lock-2 = Tuesday
date-weekday-lock-3 = Wednesday
date-weekday-lock-4 = Thursday
date-weekday-lock-5 = Friday
date-weekday-lock-6 = Saturday
date-weekday-lock-7 = Sunday
date-month-1 = January
date-month-2 = February
date-month-3 = March
date-month-4 = April
date-month-5 = May
date-month-6 = June
date-month-7 = July
date-month-8 = August
date-month-9 = September
date-month-10 = October
date-month-11 = November
date-month-12 = December
date-month-short-1 = Jan
date-month-short-2 = Feb
date-month-short-3 = Mar
date-month-short-4 = Apr
date-month-short-5 = May
date-month-short-6 = Jun
date-month-short-7 = Jul
date-month-short-8 = Aug
date-month-short-9 = Sep
date-month-short-10 = Oct
date-month-short-11 = Nov
date-month-short-12 = Dec
date-month-genitive-1 = January
date-month-genitive-2 = February
date-month-genitive-3 = March
date-month-genitive-4 = April
date-month-genitive-5 = May
date-month-genitive-6 = June
date-month-genitive-7 = July
date-month-genitive-8 = August
date-month-genitive-9 = September
date-month-genitive-10 = October
date-month-genitive-11 = November
date-month-genitive-12 = December
date-month-lock-1 = January
date-month-lock-2 = February
date-month-lock-3 = March
date-month-lock-4 = April
date-month-lock-5 = May
date-month-lock-6 = June
date-month-lock-7 = July
date-month-lock-8 = August
date-month-lock-9 = September
date-month-lock-10 = October
date-month-lock-11 = November
date-month-lock-12 = December
date-short-month-1 = Jan
date-short-month-2 = Feb
date-short-month-3 = Mar
date-short-month-4 = Apr
date-short-month-5 = May
date-short-month-6 = Jun
date-short-month-7 = Jul
date-short-month-8 = Aug
date-short-month-9 = Sep
date-short-month-10 = Oct
date-short-month-11 = Nov
date-short-month-12 = Dec
date-short-pad = no
date-ribbon = { $weekday_short }, { $month_short } { $day }
date-month-year = { $month_name } { $year }
date-greeter = { $weekday_lock }, { $month_lock } { $day }
date-greeter-locked = { $date } · { $locked }
date-lock = { $weekday_lock }, { $month_lock } { $day }, { $year } · { $locked }
date-today = Today: { $month_genitive } { $day }
date-short = { $month } { $day }, { $year }
date-relative-just-now = just now
date-relative-minutes = { $count ->
    [one] 1 min ago
   *[other] { $count } min ago
}
date-relative-hours = { $count ->
    [one] 1 hr ago
   *[other] { $count } hr ago
}
date-relative-days = { $count ->
    [one] 1 day ago
   *[other] { $count } days ago
}
