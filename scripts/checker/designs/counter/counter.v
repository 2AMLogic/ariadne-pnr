// An 8-bit counter with synchronous reset, enable and parallel load, and a
// zero flag. The smallest block the checker's SKY130 steps take end to end
// (docs/sky130-block.md): fifty cells after synthesis on sky130_fd_sc_hd.
module counter (
    input  wire       clk,
    input  wire       rst,
    input  wire       en,
    input  wire       load,
    input  wire [7:0] d,
    output wire [7:0] q,
    output wire       zero
);
    reg [7:0] cnt;

    always @(posedge clk) begin
        if (rst)
            cnt <= 8'd0;
        else if (load)
            cnt <= d;
        else if (en)
            cnt <= cnt + 8'd1;
    end

    assign q = cnt;
    assign zero = (cnt == 8'd0);
endmodule
