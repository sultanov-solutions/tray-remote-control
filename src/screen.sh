# Экран машины для окна «Экран» (src/screen_window.rs). Приходит на ввод `ssh <машина> sh`; перед ним
# программа дописывает MODE (auto - экран машины, desktop - отдельный стол, stop - завершить его), DESK (какой стол: kde или имя из xsessions; пусто - любой), AGAIN (1 - окно само пробует снова после обрыва), WIN (номер окна), W и H. Ответ: строки `TRC <ключ> <значение>`, затем `TRC go`, дальше по
# этому же соединению идёт поток RFB (VNC). Портов не открывает: сервер экрана слушает unix-сокет в
# папке, доступной только пользователю. Весь текст в скобках: sh должен дочитать его до запуска моста.
{
umask 077
say() { printf 'TRC %s\n' "$*"; }
fail() { say "error $*"; exit 0; }
has() { command -v "$1" >/dev/null 2>&1; }
uid=$(id -u)
dir=$HOME/.cache/tray-remote-control-screen
mkdir -p "$dir" 2>/dev/null
[ -d "$dir" ] && [ -O "$dir" ] && [ ! -L "$dir" ] && chmod 700 "$dir" || fail folder
sock=$dir/desktop.sock

# наш виртуальный стол жив? (номер процесса мог достаться другой программе - сверяем имя)
alive() {
  pid=$(cat "$dir/desktop.pid" 2>/dev/null)
  case $pid in ''|*[!0-9]*) return 1 ;; esac
  case $(cat "/proc/$pid/comm" 2>/dev/null) in Xvnc|Xtigervnc) [ -S "$sock" ] && [ -O "/proc/$pid" ] ;; *) return 1 ;; esac
}
# наш стол KDE жив? В файле: номер процесса kwin, адрес D-Bus, WAYLAND_DISPLAY, DISPLAY
kde_alive() {
  { read -r kpid && read -r kbus && read -r kwl && read -r kx; } 2>/dev/null < "$dir/kde.desk" || return 1
  case $kpid in ''|*[!0-9]*) return 1 ;; esac
  [ "$(cat "/proc/$kpid/comm" 2>/dev/null)" = kwin_wayland ] && [ -O "/proc/$kpid" ] || return 1
  # /run/user - у стола, который открыла прежняя версия программы
  for krun in "$dir/run" "/run/user/$uid"; do [ -S "$krun/$kwl" ] && return 0; done
  return 1
}
# всё, что запущено в нашем столе KDE: метка TRC_DESK есть только у него
kde_stop() {
  left=1
  for e in $(grep -lz '^TRC_DESK=kde$' /proc/[0-9]*/environ 2>/dev/null); do
    p=${e%/environ}
    [ -O "$p" ] || continue
    [ -z "$1" ] || case $(cat "$p/comm" 2>/dev/null) in
      pipewire*|wireplumber|krfb|systemd-socket*|kwin_*|plasma*|startplasma*|dbus-*|xdg-*|kded*|ksmserver*|Xwayland) ;;
      *) continue ;;
    esac
    kill "${p#/proc/}" 2>/dev/null && left=0
  done
  rm -f "$dir/kde.desk"
  return $left
}
if [ "$MODE" = stop ]; then
  if [ "$DESK" = kde ]; then kde_stop; else alive && kill "$pid"; fi
  say stopped
  exit 0
fi

# живой сеанс: первый процесс с экраном своего пользователя (root видит и чужие сеансы, но не экран входа)
disp= auth= wayland= own= live=
alive && own=$(tr '\0' '\n' < "/proc/$pid/cmdline" | sed -n 2p)
ns=$(readlink /proc/self/ns/mnt)
for e in $(grep -lzE '^(DISPLAY=:[0-9]|WAYLAND_DISPLAY=.)' /proc/[0-9]*/environ 2>/dev/null); do
  p=${e%/environ}
  o=$(stat -c %u "$p" 2>/dev/null) || continue
  [ "$o" = "$uid" ] || [ "$o" -ge 1000 ] || continue
  [ "$(readlink "$p/ns/mnt" 2>/dev/null)" = "$ns" ] || continue
  env=$(tr '\0' '\n' < "$e" 2>/dev/null) || continue
  case $env in *TRC_DESK=kde*) continue ;; esac
  get() { printf '%s\n' "$env" | sed -n "s/^$1=//p" | head -n 1; }
  xd=$(get DISPLAY); n=${xd#:}; n=${n%%.*}
  [ -n "$own" ] && [ ":$n" = "$own" ] && continue
  wd=$(get WAYLAND_DISPLAY)
  if [ -n "$wd" ]; then
    run=$(get XDG_RUNTIME_DIR)
    [ -n "$run" ] && [ -S "$run/${wd##*/}" ] || continue
    wayland=$wd live=$(get XDG_CURRENT_DESKTOP) bus=$(get DBUS_SESSION_BUS_ADDRESS) lang=$(get LANG) home=$(get HOME)
    break
  fi
  case $n in ''|*[!0-9]*) continue ;; esac
  [ -S "/tmp/.X11-unix/X$n" ] || continue
  x=$(tr -dc 0-9 < "/tmp/.X$n-lock" 2>/dev/null)
  case $(cat "/proc/$x/comm" 2>/dev/null) in Xvfb|Xwayland) continue ;; esac
  [ "$(get XDG_SESSION_TYPE)" = wayland ] && continue
  disp=:$n auth=$(get XAUTHORITY) live=$(get XDG_CURRENT_DESKTOP)
  [ -n "$auth" ] || { h=$(get HOME); [ -r "$h/.Xauthority" ] && auth=$h/.Xauthority; }
  break
done

# рабочий стол для отдельного сеанса: тот, в который пользователь входил последним, иначе лёгкие -
# первыми. Открытый сейчас на экране - в последнюю очередь: два стола KDE или GNOME у одного
# пользователя делят настройки и службы и мешают друг другу
family() {
  case $1 in
  *KDE*|*plasma*) echo plasmax11 plasma ;;
  *GNOME*|*gnome*|*ubuntu*) echo gnome-xorg ubuntu-xorg gnome ubuntu ;;
  *XFCE*|*xfce*) echo xfce ;;
  *innamon*) echo cinnamon cinnamon2d ;;
  *MATE*|*mate*) echo mate ;;
  *LXQt*|*lxqt*) echo lxqt ;;
  *LXDE*) echo LXDE ;;
  *[!A-Za-z0-9._-]*) ;;
  *) echo "$1" ;;
  esac
}
last=$({ timeout 3 busctl get-property org.freedesktop.Accounts "/org/freedesktop/Accounts/User$uid" org.freedesktop.Accounts.User XSession Session |
  sed -n 's/^s "\(.*\)"$/\1/p'; sed -n 's/^Session=//p' "$HOME/.dmrc"; } 2>/dev/null | grep . | head -n 1)
last=$(family "${last##*/}") now=$(family "$live")
# KDE последних версий бывает только на Wayland: такой стол работает на мониторе, которого нет, а показывает его krfb
kde=
for f in /usr/share/wayland-sessions/plasma*.desktop; do [ -r "$f" ] && command -v startplasma-wayland >/dev/null 2>&1 && { kde=1; break; }; done
desks= spare=
for f in $last xfce mate lxqt LXDE cinnamon plasmax11 plasma i3 openbox $(cd /usr/share/xsessions 2>/dev/null && ls | sed -n 's/\.desktop$//p') kde; do
  if [ $f = kde ]; then [ -n "$kde" ] || continue; else [ -r "/usr/share/xsessions/$f.desktop" ] || continue; fi
  case " $desks $spare " in *" $f "*) continue ;; esac
  same=$f; [ $f = kde ] && same=plasma
  case " $now " in *" $same "*) spare="$spare $f" ;; *) desks="$desks $f" ;; esac
done
# последним был KDE, а под X11 его нет
case " $last " in *" plasma "*) case " $desks " in *" plasma "*|*" plasmax11 "*) ;; *" kde "*) desks="kde $(printf '%s ' $desks | sed 's/\bkde\b//')" ;; esac ;; esac
desks="$desks $spare"

for pm in apt-get dnf pacman zypper none; do has $pm && break; done
say "pm $pm"
for f in $desks; do
  if [ $f = kde ]; then say "desk kde KDE Plasma"; else say "desk $f $(sed -n 's/^Name=//p' "/usr/share/xsessions/$f.desktop" | head -n 1)"; fi
done
# какой отдельный стол открыть: названный, уже работающий или единственный; иначе пусть выберет человек
desk=
for f in $desks; do [ "$f" = "$DESK" ] && desk=$f; done
if [ -z "$desk" ]; then
  if kde_alive; then desk=kde
  elif alive; then desk=$(cat "$dir/desktop.name" 2>/dev/null); desk=${desk:-${desks%% *}}
  else set -- $desks; [ $# = 1 ] && desk=$1; fi
fi
# на мониторе сеанс другого пользователя: его экран нам недоступен
if [ -z "$disp$wayland" ] && has loginctl; then
  who=$(loginctl show-session "$(loginctl show-seat seat0 -p ActiveSession --value 2>/dev/null)" -p Name -p Class 2>/dev/null)
  case $who in *Class=user*) who=$(printf '%s\n' "$who" | sed -n 's/^Name=//p'); [ "$who" = "$(id -un)" ] || say "who $who" ;; esac
fi

bridge() {
  if has socat; then b=socat
  elif has python3; then b=python3
  elif has perl; then b=perl
  else fail bridge; fi
}

# krfb (KDE) показывает настоящий экран Wayland. Сам он слушает порт на всех адресах, поэтому получает
# готовое соединение от systemd-socket-activate: тогда портов он не открывает. Для этого его библиотека
# должна быть собрана с systemd - иначе порт откроется, и такой krfb не запускаем
quiet_krfb() {
  has systemd-socket-activate && has ldd &&
    lib=$(ldd "$(command -v krfb)" 2>/dev/null | sed -n 's/.*libvncserver[^ ]* => \([^ ]*\).*/\1/p' | head -n 1) &&
    [ -n "$lib" ] && ldd "$lib" 2>/dev/null | grep -q 'libsystemd\.so'
}
# команда от имени хозяина сеанса, с его окружением
as() {
  set -- env XDG_RUNTIME_DIR="$run" DBUS_SESSION_BUS_ADDRESS="${bus:-unix:path=$run/bus}" WAYLAND_DISPLAY="$wayland" DISPLAY="$xd" \
    XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP="$live" LANG="${lang:-C.UTF-8}" HOME="$home" XDG_CONFIG_HOME="$conf" TRC_DESK="${mine:+kde}" "$@"
  if [ "$o" = "$uid" ]; then "$@"; else runuser -u "$(id -un "$o")" -- "$@"; fi
}

bridge
# два окна сразу: второе ждёт, пока первое запустит стол, а не запускает ещё один. Замок (дескриптор 9)
# снимается перед мостом; всему, что остаётся работать, он закрыт
has flock && exec 9>"$dir/lock" && flock -w 60 9
mine=
if [ "$MODE" = desktop ] || [ -z "$disp$wayland" ]; then
  # стол завершили из другого окна или вышли из него: само окно его заново не запускает
  [ "$AGAIN" != 1 ] || case $DESK in kde) kde_alive ;; '') kde_alive || alive ;; *) alive ;; esac || fail ended
  [ -n "$desks" ] || { ls /usr/share/wayland-sessions/*.desktop >/dev/null 2>&1 && fail wayland; fail none; }
  [ -n "$desk" ] || fail choose
  disp= wayland=
  [ "$desk" = kde ] && mine=1
fi
if [ -n "$mine" ]; then
  has krfb || fail krfb
  quiet_krfb || fail krfbport
  has dbus-run-session && has busctl || fail start
  # своя папка сокетов: /run/user система удаляет, когда закрылось последнее подключение, а стол должен жить дальше
  o=$uid run=$dir/run home=$HOME live=KDE lang=$LANG
  mkdir -p "$run" "$dir/bin" "$dir/kde-data" && [ ! -L "$run" ] && [ -O "$run" ] && chmod 700 "$run" || fail folder
  if kde_alive; then run=$krun; else
    # остатки прежнего стола; программы, оставленные работать после выхода (tmux, nohup), не трогаем
    i=0
    while kde_stop services && [ $i -lt 30 ]; do sleep 0.1; i=$((i + 1)); done
    # только сокеты по именам: в папку бывают подключены чужие файлы (gvfs, doc), рекурсивно удалять нельзя
    rm -f "$run"/pipewire-0* "$run"/wayland-* "$run"/trc-screen-* "$run"/iceauth_* "$run"/xauth_* 2>/dev/null
    # чтобы в терминале стола работал systemctl --user
    ln -sfn "/run/user/$uid/systemd" "$run/systemd"
    # Plasma запускает kwin сама и параметров ему не передаёт: на его месте в PATH - наш, с монитором, которого нет
    cat > "$dir/bin/kwin_wayland" <<'EOF'
#!/bin/sh
PATH=${PATH#*:}
wl= x=
prev=
for a do
  case $prev in --socket) wl=$a ;; --xwayland-display) x=$a ;; esac
  prev=$a
done
printf '%s\n' $$ "$DBUS_SESSION_BUS_ADDRESS" "$wl" "$x" > "$TRC_DIR/kde.desk"
exec kwin_wayland --virtual --width "$TRC_W" --height "$TRC_H" --no-lockscreen "$@"
EOF
    chmod 700 "$dir/bin/kwin_wayland"
    (
      cd || exit
      umask 022
      unset DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
      [ -n "$LANG" ] || for f in /etc/locale.conf /etc/default/locale; do
        LANG=$(sed -n 's/^LANG=//p' "$f" 2>/dev/null | tr -d "\"'" | head -n 1)
        [ -n "$LANG" ] && break
      done
      export LANG="${LANG:-C.UTF-8}" XDG_RUNTIME_DIR="$run" TRC_DESK=kde TRC_DIR="$dir" TRC_W="$W" TRC_H="$H"
      export XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP=KDE DESKTOP_SESSION=plasma PATH="$dir/bin:$PATH"
      # свой pipewire: тот, что держит systemd пользователя, тоже закроется с последним подключением
      # Порядок строгий: пришёл стол раньше wireplumber - картинка изредка не появляется вовсе
      if has pipewire; then
        setsid pipewire </dev/null >/dev/null 2>&1 &
        i=0
        until [ -S "$run/pipewire-0" ] || [ $i -ge 30 ]; do sleep 0.1; i=$((i + 1)); done
        p=; wireplumber --help 2>/dev/null | grep -q -- --profile && p="-p video-only"
        setsid wireplumber $p </dev/null >/dev/null 2>&1 &
        i=0
        while has wpctl && ! timeout 2 wpctl status 2>/dev/null | grep -qi 'wireplumber' && [ $i -lt 30 ]; do sleep 0.1; i=$((i + 1)); done
      fi
      # вопрос KDE о доступе появился бы внутри стола, которого ещё никто не видит. Поэтому у него своё
      # хранилище разрешений, где krfb уже разрешён; разрешения настоящего сеанса не меняются
      # --auto-start=no: иначе D-Bus мог бы запустить хранилище настоящего сеанса, и разрешение попало бы туда
      setsid dbus-run-session -- sh -c '
        store=$(sed -n "s/^Exec=//p" /usr/share/dbus-1/services/org.freedesktop.impl.portal.PermissionStore.service)
        XDG_DATA_HOME=$TRC_DIR/kde-data $store &
        i=0
        for a in "" org.kde.krfb; do
          until busctl --user --auto-start=no call org.freedesktop.impl.portal.PermissionStore /org/freedesktop/impl/portal/PermissionStore org.freedesktop.impl.portal.PermissionStore SetPermission sbssas kde-authorized true remote-desktop "$a" 1 yes || [ $i -ge 100 ]; do sleep 0.1; i=$((i + 1)); done
        done
        exec startplasma-wayland' </dev/null >"$dir/desktop.log" 2>&1 &
    ) 9>&-
    i=0
    until kde_alive && [ -S "$run/$kwl" ]; do
      [ $i -lt 200 ] || { say "log $(grep -v 'dbus-daemon\|^$' "$dir/desktop.log" 2>/dev/null | tail -n 3 | tr '\n' ' ' | cut -c 1-400)"; fail start; }
      sleep 0.1; i=$((i + 1))
    done
  fi
  bus=$kbus wayland=$kwl xd=$kx
fi
if [ -n "$wayland" ]; then
  case $live in *KDE*) ;; *) fail wayland ;; esac
  has krfb || fail krfb
  quiet_krfb || fail krfbport
  sock=$run/trc-screen-$$-$WIN.sock conf=$home/.cache/tray-remote-control-screen/krfb unit=app-org.kde.krfb@trc$$.service
  # krfb бывает один на сеанс, поэтому экран переходит к новому окну. Прежнее могло и не закрыться само: ноутбук
  # разрядился, а машина узнаёт об этом иногда через часы. В имени сокета - процесс моста и номер того окна.
  # Сама, без человека, программа отбирает экран только у своего же прежнего соединения
  for s in "$run"/trc-screen-*.sock; do
    [ -S "$s" ] || continue
    # папка чужого сеанса доступна его хозяину: имя принимаем, только если оно в точности наше
    q=${s##*/trc-screen-} w=${s##*-} q=${q%%-*} w=${w%.sock}
    case $q in ''|*[!0-9]*) continue ;; esac
    case $w in ''|*[!0-9]*) continue ;; esac
    [ "$s" = "$run/trc-screen-$q-$w.sock" ] || continue
    if tr '\0' '\n' < "/proc/$q/cmdline" 2>/dev/null | grep -qF "$s"; then
      [ "$AGAIN" = 1 ] && [ "$w" != "$WIN" ] && fail taken
      kill "$q" 2>/dev/null || fail krfbbusy
    fi
    # сокет исчезает последним, когда за тем окном всё убрано; раньше начинать нельзя - уборка закрыла бы и наш krfb
    i=0
    while [ -S "$s" ] && [ $i -lt 24 ]; do sleep 0.5; i=$((i + 1)); done
    as rm -f "$s"
  done
  i=0
  while as busctl --user status org.kde.krfb >/dev/null 2>&1; do [ $i -lt 8 ] || fail krfbbusy; sleep 0.5; i=$((i + 1)); done
  log=$dir/krfb.log
  # пока служба доступа к экрану (портал) не готова, krfb молча повисает; в только что открытом столе она поднимается не сразу
  i=0
  until as timeout 5 busctl --user get-property org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop org.freedesktop.portal.RemoteDesktop version 2>/dev/null | grep -q '[1-9]'; do
    [ $i -lt 40 ] || { say "log xdg-desktop-portal-kde"; fail start; }
    sleep 0.5; i=$((i + 1))
  done
  # свои настройки krfb, чтобы не трогать настройки пользователя. Пароль (0000, запись KDE) обязателен для
  # krfb, но ничего не защищает: защищает сокет в папке, куда входит только хозяин сеанса
  as sh -c 'umask 077; mkdir -p "$XDG_CONFIG_HOME" && printf "%b" "$1" > "$XDG_CONFIG_HOME/krfbrc"' trc '[MainWindow]\nstartMinimized=true\n[Network]\npublishService=false\n[Security]\nnoWallet=true\nallowDesktopControl=true\nallowUnattendedAccess=true\nunattendedPassword=\0357\0277\0257\0357\0277\0257\0357\0277\0257\0357\0277\0257\n[FrameBuffer]\npreferredFrameBufferPlugin=pw\n' 2>/dev/null || fail folder
  set -- systemd-socket-activate --accept -l "$sock"
  for v in XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE XDG_CURRENT_DESKTOP LANG HOME XDG_CONFIG_HOME TRC_DESK; do set -- "$@" -E $v; done
  # через видеокарту krfb отдаёт цвета в порядке RGB, через память - BGR, а объявляет всегда RGB. Без EGL путь один -
  # через память, и окно знает, что разворачивать (ui/screen.html)
  set -- "$@" -E __EGL_VENDOR_LIBRARY_FILENAMES=/dev/null krfb --nodialog
  # разрешение KDE krfb записывает, только когда выходит сам
  bye() { as timeout 5 busctl --user call org.kde.krfb /MainApplication org.qtproject.Qt.QCoreApplication quit; sleep 1; }
  # служба с таким именем нужна, чтобы KDE в вопросе о доступе назвала программу; без systemd пользователя - просто процесс
  if [ -z "$mine" ] && as sh -c 'umask 077; u=$1; shift; for v in XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE XDG_CURRENT_DESKTOP LANG HOME XDG_CONFIG_HOME; do eval "set -- -E \"$v=\$$v\" \"\$@\""; done; exec systemd-run --user --quiet --collect -p UMask=0077 --unit="$u" "$@"' trc "$unit" "$@" </dev/null >"$log" 2>&1; then
    srv=$$
    end() { bye; as systemctl --user stop "$unit"; }
  else
    # скобки обязательны: у функции в фоне sh хранит копии дескрипторов - и замка, и вывода ssh
    ( as setsid "$@" ) </dev/null >"$log" 2>&1 9>&- &
    srv=$!
    end() { bye; q=$(pgrep -o -f "^systemd-socket-activate --accept -l $sock "); as pkill -P "$q"; as kill "$q"; }
  fi
  kind=kde
  [ -n "$mine" ] && kind=kdedesk
  # окно закрылось (мост завершился) - krfb больше не нужен
  me=$$
  # изредка только что открытый стол картинку так и не отдаёт; обрываем соединение - окно подключится снова само
  picture() { ! has wpctl || XDG_RUNTIME_DIR="$run" timeout 5 wpctl status 2>/dev/null | grep -q 'krfb:'; }
  ( i=0
    while kill -0 $me 2>/dev/null; do
      sleep 1; i=$((i + 1))
      [ -z "$mine" ] || [ "$AGAIN" = 1 ] || [ $i != 6 ] || picture || kill $me
    done
    end; as rm -f "$sock" ) </dev/null >/dev/null 2>&1 9>&- &
elif [ -n "$disp" ]; then
  has x11vnc || fail x11vnc
  # свой сокет у каждого окна; x11vnc закрывается сам, когда окно отключилось
  sock=$dir/x$$.sock log=$dir/x11vnc.log
  # остались от закрытых окон (номер в имени - процесс моста)
  for o in "$dir"/x[0-9]*.sock; do q=${o##*/x}; [ -d "/proc/${q%.sock}" ] || rm -f "$o"; done
  # -rfbportv6 -1: без него x11vnc слушает порт IPv6 даже с -rfbport 0. -localhost и -allow не годятся: они отвергают и сокет
  [ -n "$auth" ] && export XAUTHORITY="$auth"
  setsid x11vnc -norc -display "$disp" -unixsock "$sock" -rfbport 0 -rfbportv6 -1 -no6 -noipv6 -listen localhost -nopw -nossl \
    -timeout 30 -xrandr -nowf -noscr -wait 10 -defer 10 -o "$log" </dev/null >/dev/null 2>&1 9>&- &
  srv=$!
  kind=mirror
elif has Xvnc; then
  log=$dir/desktop.log kind=desktop
  # уже работающий стол другого вида остаётся: окно показывает его
  alive || printf '%s\n' "$desk" > "$dir/desktop.name"
  say "opened $(cat "$dir/desktop.name" 2>/dev/null)"
  desk=/usr/share/xsessions/$desk.desktop
  if alive; then srv=$pid; else
    n=20
    while [ -e "/tmp/.X$n-lock" ] || [ -e "/tmp/.X11-unix/X$n" ]; do n=$((n + 1)); [ $n -lt 100 ] || fail display; done
    rm -f "$sock"
    # без ключа к столу подключился бы любой пользователь этой машины
    has xauth || fail xauth
    export XAUTHORITY="$dir/Xauthority"
    rm -f "$XAUTHORITY"
    # ключ - через ввод: в аргументах его увидели бы другие пользователи (ps)
    printf 'add :%s . %s\n' "$n" "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')" | xauth -q >/dev/null 2>&1
    [ -s "$XAUTHORITY" ] || fail xauth
    setsid Xvnc ":$n" -auth "$XAUTHORITY" -nolisten tcp -rfbport -1 -rfbunixpath "$sock" -rfbunixmode 0600 -SecurityTypes None \
      -geometry "${W}x$H" -depth 24 -desktop "$(uname -n)" </dev/null >"$log" 2>&1 9>&- &
    srv=$!
    echo $srv > "$dir/desktop.pid"
    i=0
    while [ ! -S "$sock" ] && kill -0 $srv 2>/dev/null && [ $i -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
    if [ -S "$sock" ]; then
      start=$(sed -n 's/^Exec=//p' "$desk" | head -n 1 | sed 's/ *%[a-zA-Z]//g')
      names=$(sed -n 's/^DesktopNames=//p' "$desk" | head -n 1 | sed 's/;*$//; s/;/:/g')
      id=${desk##*/}
      (
        cd || exit
        umask 022
        unset WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS SESSION_MANAGER
        # не везде команда по ssh получает язык системы, а без него в программах нет кириллицы
        [ -n "$LANG" ] || for f in /etc/locale.conf /etc/default/locale; do
          LANG=$(sed -n 's/^LANG=//p' "$f" 2>/dev/null | tr -d "\"'" | head -n 1)
          [ -n "$LANG" ] && break
        done
        export LANG="${LANG:-C.UTF-8}"
        export DISPLAY=":$n" XDG_SESSION_TYPE=x11 XDG_CURRENT_DESKTOP="${names:-${id%.desktop}}" DESKTOP_SESSION="${id%.desktop}"
        w=; has dbus-run-session && w='dbus-run-session --'
        # вышли из сеанса - стола больше нет
        setsid sh -c "$w sh -c \"\$1\"; grep -q vnc /proc/$srv/comm && kill $srv" trc "$start" </dev/null >>"$log" 2>&1 &
      ) 9>&-
    fi
  fi
else
  fail tigervnc
fi

i=0
while [ ! -S "$sock" ] && kill -0 "$srv" 2>/dev/null && [ $i -lt 150 ]; do sleep 0.1; i=$((i + 1)); done
[ -S "$sock" ] || { say "log $(tail -n 3 "$log" 2>/dev/null | tr '\n' ' ' | cut -c 1-400)"; fail start; }
say "kind $kind"
say go
exec 9>&-
case $b in
socat) exec socat -b 65536 - "UNIX-CONNECT:$sock" ;;
python3) exec python3 -c '
import os, select, socket, sys
s = socket.socket(socket.AF_UNIX)
s.connect(sys.argv[1])
f = s.fileno()
to = {0: f, f: 1}
while True:
    for r in select.select([0, f], [], [])[0]:
        d = os.read(r, 65536)
        if not d:
            sys.exit()
        while d:
            d = d[os.write(to[r], d):]
' "$sock" ;;
perl) exec perl -MIO::Socket::UNIX -MIO::Select -e '
my $s = IO::Socket::UNIX->new(Peer => $ARGV[0]) or exit 1;
my $i = IO::Select->new(\*STDIN, $s);
while (my @r = $i->can_read) {
  for my $r (@r) {
    sysread($r, my $d, 65536) or exit;
    my $w = $r == $s ? \*STDOUT : $s;
    my $o = 0;
    while ($o < length $d) { my $n = syswrite($w, $d, length($d) - $o, $o) or exit; $o += $n }
  }
}' "$sock" ;;
esac
exit
}
