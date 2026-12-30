# NEXUS Zsh integration
# Loaded only for interactive shells; does not replace Zsh or Oh My Zsh.

[[ -o interactive ]] || return

typeset -g NEXUS_SHELL_VERSION="0.3.0"

autoload -Uz vcs_info
zstyle ':vcs_info:git:*' formats ' %F{magenta}git:%b%f'
zstyle ':vcs_info:git:*' actionformats ' %F{magenta}git:%b|%a%f'
zstyle ':vcs_info:*' enable git

precmd_functions=(${precmd_functions:#_nexus_precmd})
preexec_functions=(${preexec_functions:#_nexus_preexec})

_nexus_preexec() {
  typeset -g NEXUS_PENDING_COMMAND="$1"
  typeset -g NEXUS_PENDING_CWD="$PWD"
}

_nexus_precmd() {
  local last_status=$?
  vcs_info

  if [[ -n "$NEXUS_PENDING_COMMAND" ]]; then
    command nx memory record \
      --command "$NEXUS_PENDING_COMMAND" \
      --cwd "$NEXUS_PENDING_CWD" \
      --exit "$last_status" 2>/dev/null
    if (( last_status != 0 )); then
      print -P "%F{yellow}NEXUS: command failed. Run 'nx why last' to inspect your history.%f"
    fi
    unset NEXUS_PENDING_COMMAND NEXUS_PENDING_CWD
  fi
}
preexec_functions+=(_nexus_preexec)
precmd_functions+=(_nexus_precmd)

setopt prompt_subst

PROMPT='%F{cyan}╭─%f %F{blue}%n%f %F{8}at%f %F{cyan}%m%f %F{8}in%f %F{blue}%~%f${vcs_info_msg_0_}'$'\n''%F{cyan}╰─%f %F{green}❯%f '
RPROMPT='%F{8}%D{%H:%M}%f'

alias nxhelp='nx help'
alias nxdoctor='nx doctor'

# Native completion for the NEXUS command tree.
_nx() {
  local -a commands
  if (( CURRENT == 2 )); then
    commands=(
      'help:Show NEXUS help'
      'version:Print version'
      'doctor:Check local environment'
      'system:Inspect system information'
      'project:Analyze the current project'
      'agent:Manage agent runtime'
      'memory:Manage local memory'
      'recall:Search personal history'
      'why:Diagnose the last failed command'
      'insights:Show adaptive insights'
      'feedback:Rate the last result'
      'speech:Manage offline speech recognition'
      'listen:Record and transcribe microphone audio'
      'transcribe:Transcribe an audio file offline'
    )
    _describe 'NEXUS commands' commands
    return
  fi

  case "$words[2]" in
    system) compadd inspect ;;
    project) compadd analyze ;;
    agent) compadd list status ;;
    daemon) compadd start status stop ;;
    memory) compadd status stats pause resume add record ;;
    why) compadd last ;;
    speech) compadd status install ;;
  esac
}
compdef _nx nx
