set platform /OpenROAD-flow-scripts/flow/platforms/nangate45
read_lef $platform/lef/NangateOpenCellLibrary.tech.lef
read_lef $platform/lef/NangateOpenCellLibrary.macro.mod.lef
read_liberty $platform/lib/NangateOpenCellLibrary_typical.lib
read_verilog /data/scripts/forced_violations/top.v
link_design top
initialize_floorplan -die_area {0 0 60 60} -core_area {10 10 50 50} -site FreePDK45_38x28_10R_NP_162NW_34O
make_tracks
place_pins -hor_layers metal3 -ver_layers metal2
global_placement
detailed_placement
global_route
detailed_route
write_def /data/work/top.def
exit 0
