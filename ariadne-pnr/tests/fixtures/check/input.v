// The synthesized input netlist: two registered bits, one inverted on each side.
module chip (clk, d, q);
  input clk;
  input [1:0] d;
  output [1:0] q;
  wire n0;
  wire n1;
  LC_INV_1 u_inv0 (.A(d[0]), .Y(n0));
  LC_DFF_1 u_dff0 (.D(n0), .CLK(clk), .Q(q[0]));
  LC_DFF_1 u_dff1 (.D(d[1]), .CLK(clk), .Q(n1));
  LC_INV_1 u_inv2 (.A(n1), .Y(q[1]));
endmodule
