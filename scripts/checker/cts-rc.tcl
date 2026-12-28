# Prints the platform RC script named by RC, so that the wire parasitics of
# the CTS request are read from the file both timing runs source.
set stream [open $::env(OPENROAD_CHECKER_RC)]
puts [read $stream]
close $stream
