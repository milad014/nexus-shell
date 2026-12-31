# MILI Zsh integration
# Loaded only for interactive shells; does not replace Zsh or Oh My Zsh.

[[ -o interactive ]] || return

typeset -g MILI_SHELL_VERSION="0.3.0"

autoload -Uz vcs_info
zstyle ':vcs_info:git:*' formats ' %F{magenta}git:%b%f'
zstyle ':vcs_info:git:*' actionformats ' %F{magenta}git:%b|%a%f'
zstyle ':vcs_info:*' enable git

precmd_functions=(${precmd_functions:#_mili_precmd})
preexec_functions=(${preexec_functions:#_mili_preexec})

_mili_preexec() {
  typeset -g MILI_PENDING_COMMAND="$1"
  typeset -g MILI_PENDING_CWD="$PWD"
}

_mili_precmd() {
  local last_status=$?
  vcs_info

  if [[ -n "$MILI_PENDING_COMMAND" ]]; then
    command mx memory record \
      --command "$MILI_PENDING_COMMAND" \
      --cwd "$MILI_PENDING_CWD" \
      --exit "$last_status" 2>/dev/null
    if (( last_status != 0 )); then
      print -P "%F{yellow}MILI: command failed. Run 'mx why last' to inspect your history.%f"
    fi
    unset MILI_PENDING_COMMAND MILI_PENDING_CWD
  fi
}
preexec_functions+=(_mili_preexec)
precmd_functions+=(_mili_precmd)

setopt prompt_subst

PROMPT='%F{cyan}╭─%f %F{blue}%n%f %F{8}at%f %F{cyan}%m%f %F{8}in%f %F{blue}%~%f${vcs_info_msg_0_}'$'\n''%F{cyan}╰─%f %F{green}❯%f '
RPROMPT='%F{8}%D{%H:%M}%f'

alias mxhelp='mx help'
alias mxdoctor='mx doctor'

# Native completion for the MILI command tree.
_mx() {
  local -a commands
  if (( CURRENT == 2 )); then
    commands=(
      'help:Show MILI help'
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
    _describe 'MILI commands' commands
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
compdef _mx mx
