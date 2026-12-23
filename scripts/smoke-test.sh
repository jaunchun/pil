#!/usr/bin/env bash
# End-to-end smoke test for pil + pilhub (Linux, macOS, or Git Bash on Windows).
#
# It builds pil, starts a throw-away hub on high ports, then drives it with curl (the web API)
# and the pil command line: accounts, login, clone, push, branches, web edits, merges, diffs,
# the commit graph, the heatmap and permissions. Nothing outside a temp folder is touched.
#
#   bash scripts/smoke-test.sh            # build and test
#   PIL_BIN=/path/to/pil bash scripts/smoke-test.sh   # test an already-built binary
set -uo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
if [ -z "${PIL_BIN:-}" ]; then
  echo "building..."; cargo build --manifest-path "$ROOT/Cargo.toml" --quiet || exit 1
  PIL_BIN="$ROOT/target/debug/pil"; [ -x "$PIL_BIN" ] || PIL_BIN="$ROOT/target/debug/pil.exe"
fi
TMP="$(mktemp -d)"; TCP=19878; WEB=19080; W="http://127.0.0.1:$WEB"
export NO_COLOR=1 RUST_BACKTRACE=0 APPDATA="$TMP/cfg" XDG_CONFIG_HOME="$TMP/cfg"   # keep logins inside the temp folder
HUB_PID=""; pass=0; fail=0
cleanup() {
  if [ -n "$HUB_PID" ]; then
    kill "$HUB_PID" 2>/dev/null || true
    wait "$HUB_PID" 2>/dev/null || true
  fi
  rm -rf "$TMP"
}
trap cleanup EXIT

pil() { "$PIL_BIN" "$@"; }
ok()   { pass=$((pass+1)); echo "  ok   $1"; }
bad()  { fail=$((fail+1)); echo "  FAIL $1"; [ -n "${2:-}" ] && echo "       got: $2"; }
# expect <description> <text that must appear> <command output...>
expect() { local d="$1" want="$2" got="$3"; if printf '%s' "$got" | grep -F -- "$want" >/dev/null; then ok "$d"; else bad "$d" "$(printf '%s' "$got" | head -c 200)"; fi; }
api() { curl -s -b "$TMP/jar-$1" -c "$TMP/jar-$1" -H 'Content-Type: application/json' -X "$2" "$W$3" ${4:+-d "$4"}; }

echo "starting hub on :$WEB / :$TCP"
"$PIL_BIN" hub --dir "$TMP/data" --port $TCP --web-port $WEB --local-only >"$TMP/hub.log" 2>&1 &
HUB_PID=$!; sleep 2

echo "shell completions"
expect "bash completion script is generated" '_pil' "$(pil completions bash)"
expect "fish completion script is generated" 'complete -c pil' "$(pil completions fish)"

echo "accounts and repositories (web API)"
expect "web page is served"            "pilhub"            "$(curl -s $W/)"
expect "first account registers"       '"user":"alice"'    "$(api a POST /api/register '{"username":"alice","password":"alicepass123"}')"
expect "first account is admin"        '"is_admin":true'   "$(api a GET /api/me)"
expect "second account registers"      '"user":"bob"'      "$(api b POST /api/register '{"username":"bob","password":"bobpass12345"}')"
expect "wrong password is refused"     'wrong username'    "$(api x POST /api/login '{"username":"alice","password":"nope"}')"
expect "public repo is created"        '"name":"notes"'    "$(api a POST /api/repos '{"name":"notes","public":true}')"
expect "private repo is created"       '"public":false'    "$(api a POST /api/repos '{"name":"vault","public":false}')"
expect "private repo is hidden from bob" 'not found'       "$(api b GET /api/repos/alice/vault)"

echo "command line: login, clone, push"
expect "pil login"                     'Logged in'         "$(echo alicepass123 | pil login --hub 127.0.0.1:$TCP --user alice 2>&1)"
cd "$TMP" && expect "pil clone (empty repo)" 'empty repository' "$(pil clone alice/notes 2>&1)"
cd "$TMP/notes"
printf '# Notes\n' > README.md; mkdir docs; echo "one" > docs/one.txt; printf 'secret.txt\n' > .pilignore; echo x > secret.txt
expect "pil push"                      'Pushed 1 commit'   "$(pil push -m 'first notes' 2>&1)"
TREE="$(api a GET '/api/repos/alice/notes/tree?branch=main')"
expect "web shows the pushed file"     'README.md'         "$TREE"
case "$TREE" in *secret.txt*) bad ".pilignore keeps secret.txt out";; *) ok ".pilignore keeps secret.txt out";; esac

echo "branches"
pil switch -c feature >/dev/null; echo "feature work" > feature.txt
expect "push a new branch"             'on feature'        "$(pil push -m 'feature work' 2>&1)"
expect "remote branch list"            'feature'           "$(pil branch -r 2>&1)"
pil switch main >/dev/null

echo "web edit, merge, pull"
TIP="$(api a GET '/api/repos/alice/notes/commits?branch=main&limit=1' | sed 's/.*"commits":\[{[^}]*"id":"\([0-9a-f]*\)".*/\1/')"
B64="$(printf 'edited in the browser\n' | base64 | tr -d '\n')"
expect "edit in the browser"           '"message":"web edit"' "$(api a POST /api/repos/alice/notes/commit "{\"branch\":\"main\",\"message\":\"web edit\",\"base\":\"$TIP\",\"changes\":[{\"path\":\"web.txt\",\"op\":\"put\",\"content_b64\":\"$B64\"}]}")"
expect "stale page edit is refused"    'changed since'     "$(api a POST /api/repos/alice/notes/commit "{\"branch\":\"main\",\"message\":\"stale\",\"base\":\"$TIP\",\"changes\":[{\"path\":\"z.txt\",\"op\":\"put\",\"content_b64\":\"eA==\"}]}")"
expect "merge feature into main (web)" '"status":"merged"' "$(api a POST /api/repos/alice/notes/merge '{"from":"feature","into":"main"}')"
expect "pil pull gets both changes"    'Pulled'            "$(pil pull 2>&1)"
[ -f web.txt ] && [ -f feature.txt ] && ok "both files are in the folder" || bad "both files are in the folder"
expect "merging again is a no-op"      'up-to-date'        "$(api a POST /api/repos/alice/notes/merge '{"from":"feature","into":"main"}')"

echo "pull merges your own work with the remote's"
echo "local edit" > local.txt
api a POST /api/repos/alice/notes/commit "{\"branch\":\"main\",\"message\":\"remote moves\",\"changes\":[{\"path\":\"remote.txt\",\"op\":\"put\",\"content_b64\":\"eA==\"}]}" >/dev/null
expect "pull merges local work"        'merged your local work' "$(pil pull 2>&1)"
expect "push after the merge"          'Pushed 1 commit'   "$(pil push 2>&1)"

echo "diff, graph, heatmap"
LAST="$(api a GET '/api/repos/alice/notes/commits?limit=1' | sed 's/.*"commits":\[{[^}]*"id":"\([0-9a-f]*\)".*/\1/')"
expect "commit diff in the web API"    '"kind":"added"'    "$(api a GET "/api/repos/alice/notes/commit/$LAST")"
expect "pil diff"                      'file(s) changed'   "$(pil diff "${LAST:0:8}" 2>&1)"
expect "pil graph shows the merge"     '[merged'           "$(pil graph 2>&1)"
expect "pil heatmap"                   'contributions'     "$(pil heatmap --plain --weeks 12 2>&1)"
expect "profile heatmap data"          '"total":'          "$(api a GET /api/users/alice)"
expect "graph data for the web"        '"rows":['          "$(api a GET /api/repos/alice/notes/graph)"

echo "permissions"
expect "read-only user can't push"     'read access'       "$(cd "$TMP" && echo bobpass12345 | pil login --hub 127.0.0.1:$TCP --user bob >/dev/null 2>&1; pil clone alice/notes bobs 2>&1 >/dev/null; cd bobs 2>/dev/null && echo b > b.txt && pil push -m x 2>&1)"
expect "collaborator can be added"     '"ok":true'         "$(api a POST /api/repos/alice/notes/collaborators '{"username":"bob"}')"
expect "CSRF from another site refused" 'cross-site'       "$(curl -s -H 'Origin: http://evil.example' -H 'Content-Type: application/json' -X POST "$W/api/repos" -d '{"name":"x"}')"

echo
echo "$pass passed, $fail failed"
[ "$fail" -eq 0 ]
