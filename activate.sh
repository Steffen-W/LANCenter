# Aktiviert die projektlokale Werkzeugumgebung: source activate.sh
_root="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
source "$_root/.venv/bin/activate"
export RUSTUP_HOME="$_root/.venv/rustup"
unset _root
