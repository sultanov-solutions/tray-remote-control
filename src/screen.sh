# Экран машины для окна «Экран» (src/screen_window.rs). Приходит на ввод `ssh <машина> sh`; перед ним
# программа дописывает MODE, W и H. Ответ: строки `TRC <ключ> <значение>`, затем `TRC go`, дальше по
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

# живой сеанс: первый процесс с DISPLAY своего пользователя (root видит и чужие сеансы, но не экран входа)
disp= auth= wayland= own=
alive && own=$(tr '\0' '\n' < "/proc/$pid/cmdline" | sed -n 2p)
ns=$(readlink /proc/self/ns/mnt)
for e in $(grep -lz '^DISPLAY=:[0-9]' /proc/[0-9]*/environ 2>/dev/null); do
  p=${e%/environ}
  o=$(stat -c %u "$p" 2>/dev/null) || continue
  [ "$o" = "$uid" ] || [ "$o" -ge 1000 ] || continue
  [ "$(readlink "$p/ns/mnt" 2>/dev/null)" = "$ns" ] || continue
  env=$(tr '\0' '\n' < "$e" 2>/dev/null) || continue
  get() { printf '%s\n' "$env" | sed -n "s/^$1=//p" | head -n 1; }
  n=$(get DISPLAY); n=${n#:}; n=${n%%.*}
  case $n in ''|*[!0-9]*) continue ;; esac
  [ ":$n" = "$own" ] && continue
  [ -S "/tmp/.X11-unix/X$n" ] || continue
  x=$(tr -dc 0-9 < "/tmp/.X$n-lock" 2>/dev/null)
  [ "$(cat "/proc/$x/comm" 2>/dev/null)" = Xvfb ] && continue
  if [ -n "$(get WAYLAND_DISPLAY)" ] || [ "$(get XDG_SESSION_TYPE)" = wayland ]; then wayland=1; continue; fi
  disp=:$n auth=$(get XAUTHORITY) wayland=
  [ -n "$auth" ] || { h=$(get HOME); [ -r "$h/.Xauthority" ] && auth=$h/.Xauthority; }
  break
done

# рабочий стол для отдельного сеанса: лёгкие - первыми, они не требуют видеокарты
desk=
for f in xfce mate lxqt LXDE cinnamon plasmax11 plasma i3 openbox; do
  [ -r "/usr/share/xsessions/$f.desktop" ] && { desk=/usr/share/xsessions/$f.desktop; break; }
done
[ -n "$desk" ] || for f in /usr/share/xsessions/*.desktop; do [ -r "$f" ] && { desk=$f; break; }; done

for pm in apt-get dnf pacman zypper none; do has $pm && break; done
say "pm $pm"
[ -n "$wayland" ] && say "wayland 1"

bridge() {
  if has socat; then b=socat
  elif has python3; then b=python3
  elif has perl; then b=perl
  else fail bridge; fi
}

bridge
if [ -n "$disp" ] && has x11vnc; then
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
  # живой сеанс есть, а показать его нечем: окно подскажет, чего не хватает
  [ -n "$disp" ] && say "missing x11vnc"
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
      run=$(sed -n 's/^Exec=//p' "$desk" | head -n 1 | sed 's/ *%[a-zA-Z]//g')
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
        setsid sh -c "$w sh -c \"\$1\"; grep -q vnc /proc/$srv/comm && kill $srv" trc "$run" </dev/null >>"$log" 2>&1 &
      )
    fi
  fi
elif [ -n "$disp" ]; then
  fail x11vnc
elif [ -n "$desk" ]; then
  fail tigervnc
elif [ -n "$wayland" ] || ls /usr/share/wayland-sessions/*.desktop >/dev/null 2>&1; then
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
