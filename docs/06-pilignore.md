# 6. `.pilignore`

A file named `.pilignore` in the **top folder** of a repository lists things pil should leave alone: build output, logs, secrets, big caches.
It is an ordinary file, so it is committed and shared like any other.

```text
# comments start with #
*.log              # any .log file, at any depth
build/             # a folder called build, anywhere (and everything inside it)
/secrets.txt       # only the top-level secrets.txt
docs/*.tmp         # .tmp files directly inside the top-level docs/ folder (a / in the middle matches the whole path)
**/cache           # a "cache" at any depth
!keep.log          # exception: do NOT ignore keep.log, even though *.log matched
```

## Rules
| Pattern | Meaning |
|---|---|
| `*` | any characters except `/` |
| `**` | any characters including `/` (`a/**/b` matches `a/b` and `a/x/y/b`) |
| `?` | one character except `/` |
| ending `/` | only match folders |
| starting `/` | match from the top of the repository only |
| a `/` in the middle | match against the whole path (`docs/*.tmp`), not just the file name |
| no `/` | match a file or folder *name* at any depth |
| starting `!` | un-ignore what an earlier line ignored |
| `#` / blank line | skipped |

The **last matching line wins**. `.pil/` is always ignored.

## Effects
- Ignored files don't show in `pil status`, aren't committed, pushed, diffed or counted.
- **Ignoring something already tracked** makes pil see it as *deleted* on the next commit (it stops tracking it; the file stays on your disk).
- An ignored **folder** is skipped entirely, so a `!` exception cannot rescue a file inside it.
- Patterns are case-sensitive. Only the top-level `.pilignore` is read (no per-folder ignore files).
- Files that arrive via `pil pull` are written even if they match your `.pilignore`; the ignore file only controls what *you* commit.

## Typical files
```text
# Rust            # Node            # Python            # Editors / OS
target/           node_modules/     __pycache__/        .vscode/
                  dist/             *.pyc               .DS_Store
                  .env              .venv/              Thumbs.db
```
