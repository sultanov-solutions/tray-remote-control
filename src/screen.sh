# Экран машины для окна «Экран» (src/screen_window.rs). Приходит на ввод `ssh <машина> sh`; перед ним
# программа дописывает MODE (auto - экран машины, desktop - отдельный стол, stop - завершить его), W и H. Ответ: строки `TRC <ключ> <значение>`, затем `TRC go`, дальше по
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
if [ "$MODE" = stop ]; then
  alive && kill "$pid"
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
desk= spare=
for f in $last xfce mate lxqt LXDE cinnamon plasmax11 plasma i3 openbox $(cd /usr/share/xsessions 2>/dev/null && ls | sed -n 's/\.desktop$//p'); do
  [ -r "/usr/share/xsessions/$f.desktop" ] || continue
  case " $now " in *" $f "*) spare=${spare:-$f}; continue ;; esac
  desk=$f
  break
done
desk=${desk:-$spare}
[ -n "$desk" ] && desk=/usr/share/xsessions/$desk.desktop

for pm in apt-get dnf pacman zypper none; do has $pm && break; done
say "pm $pm"
[ -n "$desk" ] && say "desk $(sed -n 's/^Name=//p' "$desk" | head -n 1)"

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
    XDG_SESSION_TYPE=wayland XDG_CURRENT_DESKTOP="$live" LANG="${lang:-C.UTF-8}" HOME="$home" XDG_CONFIG_HOME="$conf" "$@"
  if [ "$o" = "$uid" ]; then "$@"; else runuser -u "$(id -un "$o")" -- "$@"; fi
}

bridge
if [ "$MODE" != desktop ] && [ -n "$wayland" ]; then
  case $live in *KDE*) ;; *) fail wayland ;; esac
  has krfb || fail krfb
  quiet_krfb || fail krfbport
  # krfb бывает один на сеанс; прежнему окну нужна пара секунд, чтобы убрать свой
  i=0
  while pgrep -u "$o" -x krfb >/dev/null 2>&1; do [ $i -lt 8 ] || fail krfbbusy; sleep 0.5; i=$((i + 1)); done
  sock=$run/trc-screen-$$.sock conf=$home/.cache/tray-remote-control-screen/krfb unit=app-org.kde.krfb@trc$$.service
  log=$dir/krfb.log
  # свои настройки krfb, чтобы не трогать настройки пользователя. Пароль (0000, запись KDE) обязателен для
  # krfb, но ничего не защищает: защищает сокет в папке, куда входит только хозяин сеанса
  as sh -c 'umask 077; mkdir -p "$XDG_CONFIG_HOME" && printf "%b" "$1" > "$XDG_CONFIG_HOME/krfbrc"' trc '[MainWindow]\nstartMinimized=true\n[Network]\npublishService=false\n[Security]\nnoWallet=true\nallowDesktopControl=true\nallowUnattendedAccess=true\nunattendedPassword=\0357\0277\0257\0357\0277\0257\0357\0277\0257\0357\0277\0257\n[FrameBuffer]\npreferredFrameBufferPlugin=pw\n' 2>/dev/null || fail folder
  set -- systemd-socket-activate --accept -l "$sock"
  for v in XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE XDG_CURRENT_DESKTOP LANG HOME XDG_CONFIG_HOME; do set -- "$@" -E $v; done
  set -- "$@" krfb --nodialog
  # разрешение KDE krfb записывает, только когда выходит сам
  bye() { as timeout 5 busctl --user call org.kde.krfb /MainApplication org.qtproject.Qt.QCoreApplication quit; sleep 1; }
  # служба с таким именем нужна, чтобы KDE в вопросе о доступе назвала программу; без systemd пользователя - просто процесс
  if as sh -c 'umask 077; u=$1; shift; for v in XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY DISPLAY XDG_SESSION_TYPE XDG_CURRENT_DESKTOP LANG HOME XDG_CONFIG_HOME; do eval "set -- -E \"$v=\$$v\" \"\$@\""; done; exec systemd-run --user --quiet --collect -p UMask=0077 --unit="$u" "$@"' trc "$unit" "$@" </dev/null >"$log" 2>&1; then
    srv=$$
    end() { bye; as systemctl --user stop "$unit"; }
  else
    as setsid "$@" </dev/null >"$log" 2>&1 &
    srv=$!
    end() { bye; q=$(pgrep -o -f "^systemd-socket-activate --accept -l $sock "); as pkill -P "$q"; as kill "$q"; }
  fi
  kind=kde
  # окно закрылось (мост завершился) - krfb больше не нужен
  me=$$
  ( while kill -0 $me 2>/dev/null; do sleep 1; done; end; as rm -f "$sock" ) </dev/null >/dev/null 2>&1 &
elif [ "$MODE" != desktop ] && [ -n "$disp" ]; then
  has x11vnc || fail x11vnc
  # свой сокет у каждого окна; x11vnc закрывается сам, когда окно отключилось
  sock=$dir/x$$.sock log=$dir/x11vnc.log
  # остались от закрытых окон (номер в имени - процесс моста)
  for o in "$dir"/x[0-9]*.sock; do q=${o##*/x}; [ -d "/proc/${q%.sock}" ] || rm -f "$o"; done
  # -rfbportv6 -1: без него x11vnc слушает порт IPv6 даже с -rfbport 0. -localhost и -allow не годятся: они отвергают и сокет
  [ -n "$auth" ] && export XAUTHORITY="$auth"
  setsid x11vnc -norc -display "$disp" -unixsock "$sock" -rfbport 0 -rfbportv6 -1 -no6 -noipv6 -listen localhost -nopw -nossl \
    -timeout 30 -xrandr -nowf -noscr -wait 10 -defer 10 -o "$log" </dev/null >/dev/null 2>&1 &
  srv=$!
  kind=mirror
elif [ -n "$desk" ] && has Xvnc; then
  log=$dir/desktop.log kind=desktop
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
      -geometry "${W}x$H" -depth 24 -desktop "$(uname -n)" </dev/null >"$log" 2>&1 &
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
      )
    fi
  fi
elif [ -n "$desk" ]; then
  fail tigervnc
elif ls /usr/share/wayland-sessions/*.desktop >/dev/null 2>&1; then
  fail wayland
else
  fail none
fi

i=0
while [ ! -S "$sock" ] && kill -0 "$srv" 2>/dev/null && [ $i -lt 150 ]; do sleep 0.1; i=$((i + 1)); done
[ -S "$sock" ] || { say "log $(tail -n 3 "$log" 2>/dev/null | tr '\n' ' ' | cut -c 1-400)"; fail start; }
say "kind $kind"
say go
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
