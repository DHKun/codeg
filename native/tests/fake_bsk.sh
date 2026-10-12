#!/bin/sh
# A stand-in for BrowserSkill's `bsk`, for the tests. It answers the calls
# the settings page makes, in the shapes the real one writes (see
# `native/src/browser.rs`), and keeps what it "installs" under $HOME, which
# in a test is the test's own.
#
# Three agents: one that is there once ~/.claude is (claude-code), one that
# is there but whose skills cannot be written (codex), one that is not on
# the machine (cursor).
skill="$HOME/.claude/skills/browser-skill"

case "$1" in
    --version)
        echo "bsk 0.3.0-standin"
        ;;
    doctor)
        # Coloured, as for a terminal, and on both streams.
        printf '\033[32m✓\033[0m daemon running\n'
        printf '\033[31m×\033[0m no browser connected\n' >&2
        exit 1
        ;;
    install-skill)
        shift
        list=0
        force=0
        harness=
        while [ $# -gt 0 ]; do
            case "$1" in
                --list) list=1 ;;
                --force) force=1 ;;
                --harness) shift; harness="$1" ;;
            esac
            shift
        done
        if [ "$list" = 1 ]; then
            detected=false
            [ -d "$HOME/.claude" ] && detected=true
            installed=false
            [ -f "$skill/SKILL.md" ] && installed=true
            cat <<LIST
{
  "harnesses": [
    { "id": "codex", "skills_dir": "$HOME/.agents/skills", "detected": true, "detection_detail": "~/.codex", "installed": false },
    { "id": "claude-code", "skills_dir": "$HOME/.claude/skills", "detected": $detected, "installed": $installed },
    { "id": "cursor", "skills_dir": "$HOME/.cursor/skills", "detected": false, "installed": false }
  ]
}
LIST
            exit 0
        fi
        case "$harness" in
            claude-code)
                if [ ! -f "$skill/SKILL.md" ]; then
                    status=installed
                elif [ "$force" = 1 ]; then
                    status=updated
                else
                    status=skipped
                fi
                if [ "$status" != skipped ]; then
                    mkdir -p "$skill" && echo "# browser-skill ($status)" > "$skill/SKILL.md"
                fi
                printf '{ "success": true, "exit_code": 0, "results": [ { "harness": "claude-code", "path": "%s", "status": "%s" } ], "errors": [] }\n' "$skill" "$status"
                ;;
            *)
                printf '{ "success": false, "exit_code": 1, "results": [], "errors": [ { "harness": "%s", "message": "permission denied" } ] }\n' "$harness"
                echo "error: failed to install skill for 1 harness(es)" >&2
                exit 1
                ;;
        esac
        ;;
    *)
        echo "unknown: $*" >&2
        exit 2
        ;;
esac
