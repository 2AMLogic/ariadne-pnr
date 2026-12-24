create_clock -name clk -period 1.8
set_input_delay 0.2 -clock clk [all_inputs]
set_output_delay 0.2 -clock clk [all_outputs]
set_max_transition 0.001 [all_outputs]
set_max_capacitance 0.001 [all_inputs]
set_max_fanout 0.5 [get_ports b]
