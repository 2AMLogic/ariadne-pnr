/* ariadne.2amlogic.com physical-design workbench controller
 * Drives ariadne-wasm.wasm via Web Worker, renders the interactive SVG die
 * viewport (cells, pins, routed metal & flylines, bin density, directional
 * RUDY congestion, and analytical WA force vectors), and binds editable
 * LEF 5.8 / DEF 5.8 buffers to live WASM re-evaluation.
 */
"use strict";

const COMMON_LEF = `VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
MANUFACTURINGGRID 0.005 ;

SITE CoreSite
  CLASS CORE ;
  SYMMETRY X Y ;
  SIZE 0.400 BY 2.400 ;
END CoreSite

LAYER M1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.400 ;
  WIDTH 0.140 ;
  SPACING 0.140 ;
END M1
LAYER V12
  TYPE CUT ;
  WIDTH 0.140 ;
  SPACING 0.160 ;
END V12
LAYER M2
  TYPE ROUTING ;
  DIRECTION VERTICAL ;
  PITCH 0.400 ;
  WIDTH 0.140 ;
  SPACING 0.140 ;
END M2
LAYER V23
  TYPE CUT ;
  WIDTH 0.140 ;
  SPACING 0.160 ;
END V23
LAYER M3
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.400 ;
  WIDTH 0.160 ;
  SPACING 0.160 ;
END M3
LAYER V34
  TYPE CUT ;
  WIDTH 0.160 ;
  SPACING 0.180 ;
END V34
LAYER M4
  TYPE ROUTING ;
  DIRECTION VERTICAL ;
  PITCH 0.800 ;
  WIDTH 0.300 ;
  SPACING 0.240 ;
END M4

VIA VIA12 DEFAULT
  LAYER M1 ;
    RECT -0.090 -0.090 0.090 0.090 ;
  LAYER V12 ;
    RECT -0.070 -0.070 0.070 0.070 ;
  LAYER M2 ;
    RECT -0.090 -0.090 0.090 0.090 ;
END VIA12
VIA VIA23 DEFAULT
  LAYER M2 ;
    RECT -0.090 -0.090 0.090 0.090 ;
  LAYER V23 ;
    RECT -0.070 -0.070 0.070 0.070 ;
  LAYER M3 ;
    RECT -0.100 -0.100 0.100 0.100 ;
END VIA23
VIA VIA34 DEFAULT
  LAYER M3 ;
    RECT -0.120 -0.120 0.120 0.120 ;
  LAYER V34 ;
    RECT -0.080 -0.080 0.080 0.080 ;
  LAYER M4 ;
    RECT -0.150 -0.150 0.150 0.150 ;
END VIA34

MACRO INV_X1
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 0.800 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.120 1.050 0.280 1.350 ;
    END
  END A
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.520 1.050 0.680 1.350 ;
    END
  END Y
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 0.800 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 0.800 0.140 ;
    END
  END VSS
END INV_X1

MACRO BUF_X2
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 1.200 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.140 1.050 0.340 1.350 ;
    END
  END A
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.860 1.050 1.060 1.350 ;
    END
  END Y
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 1.200 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 1.200 0.140 ;
    END
  END VSS
END BUF_X2

MACRO NAND2_X1
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 1.200 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.140 0.700 0.320 1.000 ;
    END
  END A
  PIN B
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.460 1.400 0.640 1.700 ;
    END
  END B
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.880 1.050 1.060 1.350 ;
    END
  END Y
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 1.200 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 1.200 0.140 ;
    END
  END VSS
END NAND2_X1

MACRO XOR2_X2
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 2.000 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.180 0.750 0.380 1.050 ;
    END
  END A
  PIN B
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.780 1.350 0.980 1.650 ;
    END
  END B
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 1.620 1.050 1.820 1.350 ;
    END
  END Y
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 2.000 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 2.000 0.140 ;
    END
  END VSS
END XOR2_X2

MACRO MUX2_X2
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 2.400 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN D0
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.180 0.650 0.380 0.950 ;
    END
  END D0
  PIN D1
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.660 1.450 0.860 1.750 ;
    END
  END D1
  PIN S
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M2 ;
        RECT 1.180 0.950 1.380 1.450 ;
    END
  END S
  PIN Y
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 1.980 1.050 2.220 1.350 ;
    END
  END Y
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 2.400 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 2.400 0.140 ;
    END
  END VSS
END MUX2_X2

MACRO DFF_X1
  CLASS CORE ;
  ORIGIN 0 0 ;
  SIZE 2.800 BY 2.400 ;
  SYMMETRY X Y ;
  SITE CoreSite ;
  PIN CLK
    DIRECTION INPUT ;
    USE CLOCK ;
    PORT
      LAYER M2 ;
        RECT 0.220 0.950 0.420 1.450 ;
    END
  END CLK
  PIN D
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 0.920 1.050 1.160 1.350 ;
    END
  END D
  PIN Q
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M1 ;
        RECT 2.380 1.050 2.620 1.350 ;
    END
  END Q
  PIN VDD
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER M1 ;
        RECT 0.000 2.260 2.800 2.400 ;
    END
  END VDD
  PIN VSS
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER M1 ;
        RECT 0.000 0.000 2.800 0.140 ;
    END
  END VSS
END DFF_X1

MACRO SRAM_32X16
  CLASS BLOCK ;
  ORIGIN 0 0 ;
  SIZE 5.600 BY 6.400 ;
  PIN CLK
    DIRECTION INPUT ;
    USE CLOCK ;
    PORT
      LAYER M3 ;
        RECT 5.300 0.800 5.600 1.100 ;
    END
  END CLK
  PIN WE
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 1.600 5.600 1.900 ;
    END
  END WE
  PIN A0
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 2.500 5.600 2.800 ;
    END
  END A0
  PIN A1
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 3.300 5.600 3.600 ;
    END
  END A1
  PIN D0
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 4.200 5.600 4.500 ;
    END
  END D0
  PIN Q0
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 5.100 5.600 5.400 ;
    END
  END Q0
  PIN Q1
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER M3 ;
        RECT 5.300 5.800 5.600 6.100 ;
    END
  END Q1
  OBS
    LAYER M1 ;
      RECT 0.200 0.200 5.200 6.200 ;
    LAYER M2 ;
      RECT 0.200 0.200 5.200 6.200 ;
  END
END SRAM_32X16

END LIBRARY
`;

const PRESETS = [
  {
    id: "datapath_routed",
    label: "01 · Routed Datapath",
    fault: false,
    defaultOverlays: { cells: true, nets: true, density: false, rudy: true, wa: false },
    defaultBins: 8,
    defaultGamma: 500,
    caption:
      "Legalized 4-row, 4-bit ALU slice (16000 x 12000 DBU) with multi-layer + ROUTED Manhattan wiring on M1/M2/M3, VIA12/VIA23 transitions, and multi-pin Steiner trees.",
    lef: COMMON_LEF,
    def: `VERSION 5.8 ;
DIVIDERCHAR "/" ;
BUSBITCHARS "[]" ;
DESIGN alu4_datapath ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 16000 12000 ) ;

ROW ROW_0 CoreSite 800 1200 N DO 36 BY 1 STEP 400 0 ;
ROW ROW_1 CoreSite 800 3600 FS DO 36 BY 1 STEP 400 0 ;
ROW ROW_2 CoreSite 800 6000 N DO 36 BY 1 STEP 400 0 ;
ROW ROW_3 CoreSite 800 8400 FS DO 36 BY 1 STEP 400 0 ;

TRACKS Y 200 DO 30 STEP 400 LAYER M1 M3 ;
TRACKS X 200 DO 40 STEP 400 LAYER M2 M4 ;

COMPONENTS 16 ;
  - u_buf_a0 BUF_X2 + PLACED ( 1200 1200 ) N ;
  - u_xor_0 XOR2_X2 + PLACED ( 3200 1200 ) N ;
  - u_nand_c0 NAND2_X1 + PLACED ( 6000 1200 ) N ;
  - u_mux_0 MUX2_X2 + PLACED ( 8400 1200 ) N ;
  - u_buf_b1 BUF_X2 + PLACED ( 1600 3600 ) FS ;
  - u_xor_1 XOR2_X2 + PLACED ( 4000 3600 ) FS ;
  - u_nand_c1 NAND2_X1 + PLACED ( 6800 3600 ) FS ;
  - u_mux_1 MUX2_X2 + PLACED ( 9200 3600 ) FS ;
  - u_xor_2 XOR2_X2 + PLACED ( 2800 6000 ) N ;
  - u_nand_c2 NAND2_X1 + PLACED ( 5600 6000 ) N ;
  - u_mux_2 MUX2_X2 + PLACED ( 8000 6000 ) N ;
  - u_mux_3 MUX2_X2 + PLACED ( 11200 6000 ) N ;
  - u_clk_buf BUF_X2 + PLACED ( 1200 8400 ) FS ;
  - u_reg_0 DFF_X1 + PLACED ( 3200 8400 ) FS ;
  - u_reg_1 DFF_X1 + PLACED ( 6800 8400 ) FS ;
  - u_reg_2 DFF_X1 + PLACED ( 10800 8400 ) FS ;
END COMPONENTS

PINS 10 ;
  - clk + NET clk_in + DIRECTION INPUT + USE CLOCK
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 9600 ) N ;
  - sel + NET op_sel + DIRECTION INPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 5000 ) N ;
  - a0 + NET net_a0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 2400 ) N ;
  - b0 + NET net_b0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M2 ( -160 -160 ) ( 160 160 ) + FIXED ( 3400 200 ) N ;
  - a1 + NET net_a1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 4200 ) N ;
  - b1 + NET net_b1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 5600 ) N ;
  - a2 + NET net_a2 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 7200 ) N ;
  - y0 + NET out_y0 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 15800 8800 ) N ;
  - y1 + NET out_y1 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 15800 9600 ) N ;
  - y2 + NET out_y2 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 15800 10400 ) N ;
END PINS

NETS 16 ;
  - clk_in ( PIN clk ) ( u_clk_buf A )
    + ROUTED M3 ( 200 9600 ) ( 1440 * ) VIA23
    NEW M2 ( 1440 9600 ) ( * 9600 ) VIA12 ;
  - clk_tree ( u_clk_buf Y ) ( u_reg_0 CLK ) ( u_reg_1 CLK ) ( u_reg_2 CLK )
    + ROUTED M1 ( 2160 9600 ) ( 2400 * ) VIA12
    NEW M2 ( 2400 9600 ) ( * 10200 ) VIA23
    NEW M3 ( 2400 10200 ) ( 11120 * ) VIA23
    NEW M2 ( 3520 10200 ) ( * 9600 )
    NEW M2 ( 7120 10200 ) ( * 9600 )
    NEW M2 ( 11120 10200 ) ( * 9600 ) ;
  - op_sel ( PIN sel ) ( u_mux_0 S ) ( u_mux_1 S ) ( u_mux_2 S ) ( u_mux_3 S )
    + ROUTED M3 ( 200 5000 ) ( 12480 * ) VIA23
    NEW M2 ( 9680 5000 ) ( * 2400 )
    NEW M2 ( 10480 5000 ) ( * 4800 )
    NEW M2 ( 9280 5000 ) ( * 7200 )
    NEW M2 ( 12480 5000 ) ( * 7200 ) ;
  - net_a0 ( PIN a0 ) ( u_buf_a0 A )
    + ROUTED M1 ( 200 2400 ) ( 1440 * ) ;
  - a0_buf ( u_buf_a0 Y ) ( u_xor_0 A ) ( u_nand_c0 A )
    + ROUTED M1 ( 2160 2400 ) ( 3480 * ) VIA12
    NEW M2 ( 3480 2400 ) ( * 2050 ) VIA12
    NEW M1 ( 3480 2050 ) ( 6230 * ) ;
  - net_b0 ( PIN b0 ) ( u_xor_0 B ) ( u_nand_c0 B )
    + ROUTED M2 ( 3400 200 ) ( * 2700 ) VIA12
    NEW M1 ( 3400 2700 ) ( 6550 * ) ;
  - sum_0 ( u_xor_0 Y ) ( u_mux_0 D0 )
    + ROUTED M1 ( 4920 2400 ) ( 8680 * ) VIA12
    NEW M2 ( 8680 2400 ) ( * 2000 ) ;
  - carry_0 ( u_nand_c0 Y ) ( u_mux_0 D1 ) ( u_xor_1 A ) ( u_nand_c1 A )
    + ROUTED M1 ( 6970 2400 ) ( 7400 * ) VIA12
    NEW M2 ( 7400 2400 ) ( * 5150 ) VIA23
    NEW M3 ( 4280 5150 ) ( 9160 * ) ;
  - net_a1 ( PIN a1 ) ( u_buf_b1 A )
    + ROUTED M1 ( 200 4200 ) ( 1840 * ) VIA12
    NEW M2 ( 1840 4200 ) ( * 4800 ) ;
  - net_b1 ( PIN b1 ) ( u_buf_b1 Y ) ( u_xor_1 B ) ( u_nand_c1 B )
    + ROUTED M3 ( 200 5600 ) ( 7350 * ) VIA23
    NEW M2 ( 4880 5600 ) ( * 4500 ) ;
  - carry_1 ( u_nand_c1 Y ) ( u_xor_2 A ) ( u_nand_c2 A ) ( u_mux_1 D1 )
    + ROUTED M2 ( 7770 4800 ) ( * 6900 ) VIA23
    NEW M3 ( 3080 6900 ) ( 9960 * ) ;
  - net_a2 ( PIN a2 ) ( u_xor_2 B ) ( u_nand_c2 B ) ( u_mux_3 D0 )
    + ROUTED M3 ( 200 7200 ) ( 11480 * ) ;
  - mux0_q ( u_mux_0 Y ) ( u_reg_0 D )
    + ROUTED M2 ( 10500 2400 ) ( * 9200 ) VIA23
    NEW M3 ( 4240 9200 ) ( 10500 * ) ;
  - out_y0 ( u_reg_0 Q ) ( PIN y0 )
    + ROUTED M3 ( 5700 8800 ) ( 15800 * ) ;
  - out_y1 ( u_mux_1 Y ) ( u_reg_1 D ) ( u_reg_1 Q ) ( PIN y1 )
    + ROUTED M2 ( 11300 4800 ) ( * 9600 ) VIA23
    NEW M3 ( 7840 9600 ) ( 15800 * ) ;
  - out_y2 ( u_mux_2 Y ) ( u_mux_3 Y ) ( u_reg_2 D ) ( u_reg_2 Q ) ( PIN y2 )
    + ROUTED M2 ( 10100 7200 ) ( * 10400 ) VIA23
    NEW M3 ( 10100 10400 ) ( 15800 * ) ;
END NETS

SPECIALNETS 2 ;
  - VDD ( * VDD ) + USE POWER
    + FIXED M1 240 ( 800 3600 ) ( 15200 * )
    NEW M1 240 ( 800 8400 ) ( 15200 * ) ;
  - VSS ( * VSS ) + USE GROUND
    + FIXED M1 240 ( 800 1200 ) ( 15200 * )
    NEW M1 240 ( 800 6000 ) ( 15200 * ) ;
END SPECIALNETS

END DESIGN
`
  },
  {
    id: "crossbar_hotspot",
    label: "02 · Crossbar RUDY",
    fault: false,
    defaultOverlays: { cells: true, nets: true, density: false, rudy: true, wa: false },
    defaultBins: 8,
    defaultGamma: 500,
    caption:
      "4x4 switch fabric packed into the central core under a 2-layer track budget (M1/M2). Multi-fanout crossbar buses drive central RUDY track demand past 1.00x capacity, illuminating congestion overflow bins in neon-red.",
    lef: COMMON_LEF,
    def: `VERSION 5.8 ;
DIVIDERCHAR "/" ;
BUSBITCHARS "[]" ;
DESIGN crossbar_4x4_hotspot ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 16000 12000 ) ;

ROW ROW_0 CoreSite 800 1200 N DO 36 BY 1 STEP 400 0 ;
ROW ROW_1 CoreSite 800 3600 FS DO 36 BY 1 STEP 400 0 ;
ROW ROW_2 CoreSite 800 6000 N DO 36 BY 1 STEP 400 0 ;
ROW ROW_3 CoreSite 800 8400 FS DO 36 BY 1 STEP 400 0 ;

# Constrained 2-layer signal track supply so crossbar demand exceeds center capacity.
TRACKS Y 400 DO 15 STEP 800 LAYER M1 ;
TRACKS X 400 DO 20 STEP 800 LAYER M2 ;

COMPONENTS 20 ;
  - u_in0 BUF_X2 + PLACED ( 4400 3600 ) FS ;
  - u_in1 BUF_X2 + PLACED ( 4400 6000 ) N ;
  - u_in2 BUF_X2 + PLACED ( 5600 1200 ) N ;
  - u_in3 BUF_X2 + PLACED ( 5600 8400 ) FS ;
  - u_sw00 MUX2_X2 + PLACED ( 5600 3600 ) FS ;
  - u_sw01 MUX2_X2 + PLACED ( 8000 3600 ) FS ;
  - u_sw10 MUX2_X2 + PLACED ( 5600 6000 ) N ;
  - u_sw11 MUX2_X2 + PLACED ( 8000 6000 ) N ;
  - u_sw20 NAND2_X1 + PLACED ( 6800 1200 ) N ;
  - u_sw21 NAND2_X1 + PLACED ( 8000 1200 ) N ;
  - u_sw30 NAND2_X1 + PLACED ( 6800 8400 ) FS ;
  - u_sw31 NAND2_X1 + PLACED ( 8000 8400 ) FS ;
  - u_arb0 XOR2_X2 + PLACED ( 10400 3600 ) FS ;
  - u_arb1 XOR2_X2 + PLACED ( 10400 6000 ) N ;
  - u_arb2 NAND2_X1 + PLACED ( 9200 1200 ) N ;
  - u_arb3 NAND2_X1 + PLACED ( 9200 8400 ) FS ;
  - u_out0 DFF_X1 + PLACED ( 10400 1200 ) N ;
  - u_out1 DFF_X1 + PLACED ( 12400 3600 ) FS ;
  - u_out2 DFF_X1 + PLACED ( 12400 6000 ) N ;
  - u_out3 DFF_X1 + PLACED ( 10400 8400 ) FS ;
END COMPONENTS

PINS 9 ;
  - clk + NET clk + DIRECTION INPUT + USE CLOCK
    + LAYER M2 ( -140 -140 ) ( 140 140 ) + FIXED ( 8000 200 ) N ;
  - sel0 + NET sel0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M2 ( -140 -140 ) ( 140 140 ) + FIXED ( 7200 11800 ) N ;
  - sel1 + NET sel1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M2 ( -140 -140 ) ( 140 140 ) + FIXED ( 8800 200 ) N ;
  - req0 + NET req0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 200 4600 ) N ;
  - req1 + NET req1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 200 7400 ) N ;
  - gnt0 + NET gnt0 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 15800 4600 ) N ;
  - gnt1 + NET gnt1 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 15800 7400 ) N ;
  - gnt2 + NET gnt2 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 15800 2400 ) N ;
  - gnt3 + NET gnt3 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 15800 9600 ) N ;
END PINS

NETS 26 ;
  - clk ( PIN clk ) ( u_out0 CLK ) ( u_out1 CLK ) ( u_out2 CLK ) ( u_out3 CLK ) ;
  - sel0 ( PIN sel0 ) ( u_sw00 S ) ( u_sw01 S ) ( u_sw10 S ) ( u_sw11 S ) ;
  - sel1 ( PIN sel1 ) ( u_arb0 A ) ( u_arb1 A ) ( u_arb2 A ) ( u_arb3 A ) ;
  - req0 ( PIN req0 ) ( u_in0 A ) ( u_sw11 D0 ) ;
  - req1 ( PIN req1 ) ( u_in1 A ) ( u_sw01 D0 ) ;
  - bus_a ( u_in0 Y ) ( u_sw00 D0 ) ( u_sw10 D1 ) ( u_sw21 A ) ( u_sw31 A ) ( u_arb1 B ) ;
  - bus_b ( u_in1 Y ) ( u_sw00 D1 ) ( u_sw10 D0 ) ( u_sw20 A ) ( u_sw30 A ) ( u_arb0 B ) ;
  - bus_c ( u_in2 Y ) ( u_sw01 D1 ) ( u_sw11 D1 ) ( u_sw30 B ) ( u_sw31 B ) ;
  - bus_d ( u_in3 Y ) ( u_sw00 D0 ) ( u_sw11 D0 ) ( u_sw20 B ) ( u_sw21 B ) ;
  - x_00 ( u_sw00 Y ) ( u_sw11 D1 ) ( u_arb1 A ) ( u_arb3 B ) ;
  - x_01 ( u_sw01 Y ) ( u_sw10 D0 ) ( u_arb0 A ) ( u_arb2 B ) ;
  - x_10 ( u_sw10 Y ) ( u_sw01 D0 ) ( u_arb2 A ) ( u_out3 D ) ;
  - x_11 ( u_sw11 Y ) ( u_sw00 D1 ) ( u_arb3 A ) ( u_out0 D ) ;
  - x_20 ( u_sw20 Y ) ( u_sw31 B ) ( u_arb1 B ) ;
  - x_21 ( u_sw21 Y ) ( u_sw30 B ) ( u_arb0 B ) ;
  - x_30 ( u_sw30 Y ) ( u_sw21 B ) ( u_out1 D ) ;
  - x_31 ( u_sw31 Y ) ( u_sw20 B ) ( u_out2 D ) ;
  - diag_p ( u_in2 A ) ( u_sw31 Y ) ( u_arb1 Y ) ( u_sw00 S ) ;
  - diag_q ( u_in3 A ) ( u_sw21 Y ) ( u_arb0 Y ) ( u_sw10 S ) ;
  - ring_0 ( u_sw00 Y ) ( u_sw11 S ) ( u_arb0 B ) ( u_sw30 A ) ;
  - ring_1 ( u_sw10 Y ) ( u_sw01 S ) ( u_arb1 B ) ( u_sw20 A ) ;
  - ring_2 ( u_arb2 Y ) ( u_sw10 D1 ) ( u_sw01 D1 ) ( u_arb3 B ) ;
  - gnt0 ( u_out1 Q ) ( PIN gnt0 ) ;
  - gnt1 ( u_out2 Q ) ( PIN gnt1 ) ;
  - gnt2 ( u_out0 Q ) ( PIN gnt2 ) ;
  - gnt3 ( u_out3 Q ) ( PIN gnt3 ) ;
END NETS

END DESIGN
`
  },
  {
    id: "macro_channel_wa",
    label: "03 · Macro WA ∇",
    fault: false,
    defaultOverlays: { cells: true, nets: true, density: true, rudy: false, wa: true },
    defaultBins: 8,
    defaultGamma: 500,
    caption:
      "Dual FIXED SRAM_32X16 blocks framing a narrow standard-cell channel. Movable PLACED cells sit displaced from their macro ports; analytical -grad(WA) vectors point directly toward the wirelength minimum. Click 'Step -∇WA' to descend live in WASM.",
    lef: COMMON_LEF,
    def: `VERSION 5.8 ;
DIVIDERCHAR "/" ;
BUSBITCHARS "[]" ;
DESIGN dual_sram_channel ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 20000 16000 ) ;

# Lower full-width standard-cell rows
ROW ROW_0 CoreSite 1200 1200 N DO 44 BY 1 STEP 400 0 ;
ROW ROW_1 CoreSite 1200 3600 FS DO 44 BY 1 STEP 400 0 ;
ROW ROW_2 CoreSite 1200 6000 N DO 44 BY 1 STEP 400 0 ;

# Narrow inter-SRAM placement channel rows (x = 7600..12400)
ROW CHAN_0 CoreSite 7600 8800 N DO 12 BY 1 STEP 400 0 ;
ROW CHAN_1 CoreSite 7600 11200 FS DO 12 BY 1 STEP 400 0 ;

TRACKS Y 200 DO 40 STEP 400 LAYER M1 M3 ;
TRACKS X 200 DO 50 STEP 400 LAYER M2 M4 ;

COMPONENTS 14 ;
  - u_sram_west SRAM_32X16 + FIXED ( 1200 8400 ) N ;
  - u_sram_east SRAM_32X16 + FIXED ( 13200 8400 ) FN ;
  - u_bridge_0 MUX2_X2 + PLACED ( 2000 1200 ) N ;
  - u_bridge_1 MUX2_X2 + PLACED ( 15600 1200 ) N ;
  - u_xor_bus0 XOR2_X2 + PLACED ( 16400 3600 ) FS ;
  - u_xor_bus1 XOR2_X2 + PLACED ( 1600 3600 ) FS ;
  - u_addr_dec0 NAND2_X1 + PLACED ( 14800 6000 ) N ;
  - u_addr_dec1 NAND2_X1 + PLACED ( 6000 6000 ) N ;
  - u_we_drv BUF_X2 + PLACED ( 9600 1200 ) N ;
  - u_clk_chan BUF_X2 + PLACED ( 12000 1200 ) N ;
  - u_reg_q0 DFF_X1 + PLACED ( 2400 6000 ) N ;
  - u_reg_q1 DFF_X1 + PLACED ( 12800 3600 ) FS ;
  - u_inv_fb0 INV_X1 + PLACED ( 8400 11200 ) FS ;
  - u_inv_fb1 INV_X1 + PLACED ( 10800 8800 ) N ;
END COMPONENTS

PINS 8 ;
  - clk + NET clk_root + DIRECTION INPUT + USE CLOCK
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 10000 15800 ) N ;
  - we_in + NET net_we + DIRECTION INPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 7600 15800 ) N ;
  - addr0 + NET net_a0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 200 6800 ) N ;
  - addr1 + NET net_a1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -160 -160 ) ( 160 160 ) + FIXED ( 19800 6800 ) N ;
  - din0 + NET net_din0 + DIRECTION INPUT + USE SIGNAL
    + LAYER M2 ( -160 -160 ) ( 160 160 ) + FIXED ( 6000 200 ) N ;
  - din1 + NET net_din1 + DIRECTION INPUT + USE SIGNAL
    + LAYER M2 ( -160 -160 ) ( 160 160 ) + FIXED ( 14000 200 ) N ;
  - dout0 + NET net_dout0 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M3 ( -160 -160 ) ( 160 160 ) + FIXED ( 12400 15800 ) N ;
  - dout1 + NET net_dout1 + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M2 ( -160 -160 ) ( 160 160 ) + FIXED ( 10000 200 ) N ;
END PINS

NETS 16 ;
  - clk_root ( PIN clk ) ( u_clk_chan A ) ;
  - clk_dist ( u_clk_chan Y ) ( u_sram_west CLK ) ( u_sram_east CLK ) ( u_reg_q0 CLK ) ( u_reg_q1 CLK ) ;
  - net_we ( PIN we_in ) ( u_we_drv A ) ;
  - we_chan ( u_we_drv Y ) ( u_sram_west WE ) ( u_sram_east WE ) ;
  - net_a0 ( PIN addr0 ) ( u_addr_dec0 A ) ( u_sram_west A0 ) ;
  - net_a1 ( PIN addr1 ) ( u_addr_dec1 A ) ( u_sram_east A0 ) ;
  - dec_cross0 ( u_addr_dec0 Y ) ( u_sram_west A1 ) ( u_bridge_0 S ) ;
  - dec_cross1 ( u_addr_dec1 Y ) ( u_sram_east A1 ) ( u_bridge_1 S ) ;
  - sram_w_q0 ( u_sram_west Q0 ) ( u_xor_bus0 A ) ( u_bridge_1 D0 ) ( u_inv_fb0 A ) ;
  - sram_w_q1 ( u_sram_west Q1 ) ( u_bridge_0 D0 ) ( u_reg_q1 D ) ;
  - sram_e_q0 ( u_sram_east Q0 ) ( u_xor_bus1 A ) ( u_bridge_0 D1 ) ( u_inv_fb1 A ) ;
  - sram_e_q1 ( u_sram_east Q1 ) ( u_bridge_1 D1 ) ( u_reg_q0 D ) ;
  - net_din0 ( PIN din0 ) ( u_xor_bus0 B ) ( u_inv_fb0 Y ) ;
  - net_din1 ( PIN din1 ) ( u_xor_bus1 B ) ( u_inv_fb1 Y ) ;
  - wr_data_w ( u_xor_bus1 Y ) ( u_bridge_0 Y ) ( u_sram_west D0 ) ;
  - wr_data_e ( u_xor_bus0 Y ) ( u_bridge_1 Y ) ( u_sram_east D0 ) ( u_reg_q0 Q ) ( PIN dout0 ) ( u_reg_q1 Q ) ( PIN dout1 ) ;
END NETS

END DESIGN
`
  },
  {
    id: "lef_def_mismatch",
    label: "04 · Span Fault",
    fault: true,
    repairFrom: "NAND4_FAST_X8",
    repairTo: "NAND2_X1",
    defaultOverlays: { cells: true, nets: true, density: false, rudy: false, wa: false },
    defaultBins: 8,
    defaultGamma: 500,
    caption:
      "Deliberate LEF/DEF cross-check failure: instance u_bad_stage references undeclared macro NAND4_FAST_X8. ariadne_pnr::def::validate pinpoints the exact UTF-8 byte span in DEF while still rendering valid floorplan context.",
    lef: COMMON_LEF,
    def: `VERSION 5.8 ;
DIVIDERCHAR "/" ;
BUSBITCHARS "[]" ;
DESIGN mismatch_crosscheck ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 12000 9600 ) ;

ROW ROW_0 CoreSite 800 1200 N DO 26 BY 1 STEP 400 0 ;
ROW ROW_1 CoreSite 800 3600 FS DO 26 BY 1 STEP 400 0 ;
ROW ROW_2 CoreSite 800 6000 N DO 26 BY 1 STEP 400 0 ;

TRACKS Y 200 DO 24 STEP 400 LAYER M1 M3 ;
TRACKS X 200 DO 30 STEP 400 LAYER M2 M4 ;

COMPONENTS 6 ;
  - u_in_buf BUF_X2 + PLACED ( 1200 1200 ) N ;
  - u_xor_a XOR2_X2 + PLACED ( 3600 1200 ) N ;
  - u_bad_stage NAND4_FAST_X8 + PLACED ( 6400 3600 ) FS ;
  - u_mux_out MUX2_X2 + PLACED ( 6000 6000 ) N ;
  - u_reg_out DFF_X1 + PLACED ( 8400 6000 ) N ;
  - u_inv_clk INV_X1 + PLACED ( 1600 6000 ) N ;
END COMPONENTS

PINS 4 ;
  - clk + NET clk + DIRECTION INPUT + USE CLOCK
    + LAYER M2 ( -140 -140 ) ( 140 140 ) + FIXED ( 200 7200 ) N ;
  - in_a + NET n_a + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 200 2400 ) N ;
  - in_b + NET n_b + DIRECTION INPUT + USE SIGNAL
    + LAYER M1 ( -140 -140 ) ( 140 140 ) + FIXED ( 200 4800 ) N ;
  - out_q + NET n_q + DIRECTION OUTPUT + USE SIGNAL
    + LAYER M3 ( -140 -140 ) ( 140 140 ) + FIXED ( 11800 7200 ) N ;
END PINS

NETS 6 ;
  - clk ( PIN clk ) ( u_inv_clk A ) ( u_reg_out CLK ) ;
  - n_a ( PIN in_a ) ( u_in_buf A ) ;
  - n_a_buf ( u_in_buf Y ) ( u_xor_a A ) ( u_bad_stage A ) ;
  - n_b ( PIN in_b ) ( u_xor_a B ) ( u_bad_stage B ) ( u_mux_out S ) ;
  - n_stage ( u_xor_a Y ) ( u_mux_out D0 ) ( u_bad_stage Y ) ( u_mux_out D1 ) ;
  - n_q ( u_mux_out Y ) ( u_reg_out D ) ( u_reg_out Q ) ( PIN out_q ) ;
END NETS

END DESIGN
`
  }
];

const SVG_NS = "http://www.w3.org/2000/svg";
const BASE_VIEW_W = 840;
const BASE_VIEW_H = 640;

const state = {
  presetId: PRESETS[0].id,
  gridBins: 8,
  waGamma: 500,
  activeTab: "nets",
  overlays: {
    cells: true,
    nets: true,
    density: false,
    rudy: true,
    wa: false
  },
  selectedNet: null,
  lastResult: null,
  lastWallMs: null,
  reqSeq: 0,
  worker: null,
  viewBox: { x: 0, y: 0, w: BASE_VIEW_W, h: BASE_VIEW_H },
  drag: null
};

const dom = {};

function initDomRefs() {
  dom.wasmStatus = document.getElementById("wasm-status");
  dom.wasmStatusText = document.getElementById("wasm-status-text");
  dom.presetButtons = document.getElementById("preset-buttons");
  dom.presetCaption = document.getElementById("preset-caption");
  dom.diagBanner = document.getElementById("diagnostic-banner");

  dom.kpiHpwl = document.getElementById("kpi-hpwl");
  dom.kpiHpwlSub = document.getElementById("kpi-hpwl-sub");
  dom.kpiSteiner = document.getElementById("kpi-steiner");
  dom.kpiSteinerSub = document.getElementById("kpi-steiner-sub");
  dom.kpiDensity = document.getElementById("kpi-density");
  dom.kpiDensitySub = document.getElementById("kpi-density-sub");
  dom.kpiCardRudy = document.getElementById("kpi-card-rudy");
  dom.kpiRudy = document.getElementById("kpi-rudy");
  dom.kpiRudySub = document.getElementById("kpi-rudy-sub");
  dom.kpiPop = document.getElementById("kpi-population");
  dom.kpiPopSub = document.getElementById("kpi-population-sub");
  dom.kpiWall = document.getElementById("kpi-wall");
  dom.kpiWallSub = document.getElementById("kpi-wall-sub");

  dom.dieDimensionsTag = document.getElementById("die-dimensions-tag");
  dom.dieSvg = document.getElementById("die-svg");
  dom.inspectorReadout = document.getElementById("inspector-readout");
  dom.heatmapLegend = document.getElementById("heatmap-legend");

  dom.ovCells = document.getElementById("ov-cells");
  dom.ovNets = document.getElementById("ov-nets");
  dom.ovDensity = document.getElementById("ov-density");
  dom.ovRudy = document.getElementById("ov-rudy");
  dom.ovWa = document.getElementById("ov-wa");

  dom.editorDef = document.getElementById("editor-def");
  dom.editorLef = document.getElementById("editor-lef");
  dom.jsonReceipt = document.getElementById("json-receipt");
  dom.defMetaStats = document.getElementById("def-meta-stats");
  dom.lefMetaStats = document.getElementById("lef-meta-stats");
  dom.jsonMetaStats = document.getElementById("json-meta-stats");

  dom.netsTbody = document.getElementById("nets-tbody");
  dom.rudyTbody = document.getElementById("rudy-tbody");
  dom.netsTableMeta = document.getElementById("nets-table-meta");
  dom.rudyTableMeta = document.getElementById("rudy-table-meta");
  dom.btnClearNet = document.getElementById("btn-clear-net");
}

function setStatus(kind, text) {
  dom.wasmStatus.className = "status-indicator " + kind;
  dom.wasmStatusText.textContent = text;
}

function formatNumber(n, decimals = 0) {
  if (n == null || !Number.isFinite(n)) return "--";
  return n.toLocaleString("en-US", {
    minimumFractionDigits: decimals,
    maximumFractionDigits: decimals
  });
}

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function initWorker() {
  const wasmUrl = new URL("./assets/wasm/ariadne-wasm.wasm", window.location.href).href;
  const worker = new Worker("./assets/workbench-worker.js");
  state.worker = worker;

  worker.onmessage = (ev) => {
    const msg = ev.data || {};
    if (msg.type === "ready") {
      setStatus("status-ready", "WASM · READY");
      return;
    }
    if (msg.id !== state.reqSeq) {
      return;
    }
    if (msg.type === "result") {
      state.lastResult = msg.response;
      state.lastWallMs = msg.wallMs;
      applyEvaluationResult(msg.response, msg.wallMs);
    } else if (msg.type === "error") {
      setStatus("status-alert", "WASM RUNTIME ERROR");
      renderRuntimeError(msg.error || "Unknown WebAssembly failure");
    }
  };

  worker.onerror = (err) => {
    setStatus("status-alert", "WORKER ERROR");
    renderRuntimeError(err && err.message ? err.message : "Failed loading workbench-worker.js");
  };

  worker.postMessage({ id: 0, type: "init", wasmUrl });
}

function evaluateInWasm() {
  if (!state.worker) return;
  const wasmUrl = new URL("./assets/wasm/ariadne-wasm.wasm", window.location.href).href;
  const lef = dom.editorLef.value;
  const def = dom.editorDef.value;
  updateEditorMeta();

  const id = ++state.reqSeq;
  state.worker.postMessage({
    id,
    type: "evaluate",
    wasmUrl,
    request: {
      gridBins: state.gridBins,
      waGamma: state.waGamma,
      lef,
      def
    }
  });
}

function updateEditorMeta() {
  const defText = dom.editorDef.value;
  const lefText = dom.editorLef.value;
  dom.defMetaStats.textContent = `${defText.split("\n").length} lines · ${defText.length} bytes`;
  dom.lefMetaStats.textContent = `${lefText.split("\n").length} lines · ${lefText.length} bytes`;
}

function loadPreset(presetId) {
  const preset = PRESETS.find((p) => p.id === presetId) || PRESETS[0];
  state.presetId = preset.id;
  state.selectedNet = null;
  dom.btnClearNet.classList.add("is-hidden");

  state.gridBins = preset.defaultBins;
  state.waGamma = preset.defaultGamma;
  state.overlays = { ...preset.defaultOverlays };

  syncControlButtons();
  if (dom.presetCaption) dom.presetCaption.textContent = preset.caption;
  dom.editorLef.value = preset.lef;
  dom.editorDef.value = preset.def;
  resetZoom();
  evaluateInWasm();
}

function syncControlButtons() {
  document.querySelectorAll(".preset-btn").forEach((btn) => {
    btn.classList.toggle("is-active", btn.dataset.preset === state.presetId);
  });
  document.querySelectorAll("[data-bins]").forEach((btn) => {
    btn.classList.toggle("is-active", Number(btn.dataset.bins) === state.gridBins);
  });
  document.querySelectorAll("[data-gamma]").forEach((btn) => {
    btn.classList.toggle("is-active", Number(btn.dataset.gamma) === state.waGamma);
  });
  dom.ovCells.checked = state.overlays.cells;
  dom.ovNets.checked = state.overlays.nets;
  dom.ovDensity.checked = state.overlays.density;
  dom.ovRudy.checked = state.overlays.rudy;
  dom.ovWa.checked = state.overlays.wa;
}

function switchTab(tabName) {
  state.activeTab = tabName;
  document.querySelectorAll(".tab-btn").forEach((btn) => {
    const active = btn.dataset.tab === tabName;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
  });
  document.querySelectorAll(".tab-pane").forEach((pane) => {
    pane.classList.toggle("is-active", pane.id === `pane-${tabName}`);
  });
}

function renderRuntimeError(message) {
  dom.diagBanner.classList.remove("is-hidden");
  dom.diagBanner.innerHTML = `
    <div class="diag-header">
      <span class="diag-badge">WASM EXECUTION FAULT</span>
    </div>
    <p class="diag-message">${escapeHtml(message)}</p>
  `;
}

function applyEvaluationResult(res, wallMs) {
  if (res.ok && res.metrics_report) {
    setStatus("status-ready", `WASM · READY (${wallMs.toFixed(1)} ms)`);
    dom.diagBanner.classList.add("is-hidden");
    dom.diagBanner.innerHTML = "";
    updateKpisSuccess(res, wallMs);
    const prettyJson = JSON.stringify(res.metrics_report, null, 2);
    dom.jsonReceipt.textContent = prettyJson;
    dom.jsonMetaStats.textContent = `${prettyJson.split("\n").length} lines · schema ${res.metrics_report.schema}`;
    renderNetsTable(res);
    renderRudyTable(res.metrics_report);
  } else {
    setStatus("status-alert", `DIAGNOSTIC · ${res.stage || "error"}`);
    renderDiagnosticsBanner(res);
    updateKpisFailure(res, wallMs);
    const receiptObj = res.metrics_error || {
      schema: res.schema,
      ok: false,
      stage: res.stage,
      diagnostics: res.diagnostics
    };
    const prettyJson = JSON.stringify(receiptObj, null, 2);
    dom.jsonReceipt.textContent = prettyJson;
    dom.jsonMetaStats.textContent = `diagnostic receipt (${res.stage})`;
    renderNetsTable(res);
    renderRudyTable(null);
  }

  renderDieViewport(res);
  renderLegend(res);
}

function updateKpisSuccess(res, wallMs) {
  const report = res.metrics_report;
  const dbuPerUm = (report.units && report.units.def_dbu_per_micron) || 1000;
  const hpwl = report.wirelength.total_hpwl;
  const steiner = report.wirelength.total_steiner;

  dom.kpiHpwl.textContent = formatNumber(hpwl, hpwl % 1 === 0 ? 0 : 1);
  dom.kpiHpwlSub.textContent = `(${(hpwl / dbuPerUm).toFixed(1)} um)`;

  dom.kpiSteiner.textContent = formatNumber(steiner, steiner % 1 === 0 ? 0 : 1);
  dom.kpiSteinerSub.textContent = "";

  const util = report.density.utilization || [];
  const peakUtil = util.length ? Math.max(...util) : 0;
  dom.kpiDensity.textContent = `${(peakUtil * 100).toFixed(1)}%`;
  dom.kpiDensitySub.textContent = `(${report.grid.columns}x${report.grid.rows})`;

  const hotspots = (report.rudy && report.rudy.hotspots && report.rudy.hotspots.items) || [];
  const topHot = hotspots[0] || null;
  const isOverflow = topHot && (topHot.ratio == null || topHot.ratio > 1.0);
  dom.kpiCardRudy.classList.toggle("is-hotspot-alert", Boolean(isOverflow));
  if (topHot) {
    dom.kpiRudy.textContent = topHot.ratio != null ? `${topHot.ratio.toFixed(2)}x` : "INF";
    dom.kpiRudySub.textContent = `(${topHot.x},${topHot.y})${isOverflow ? " OVERFLOW" : ""}`;
  } else {
    dom.kpiRudy.textContent = "0.00x";
    dom.kpiRudySub.textContent = "";
  }

  const pop = report.population;
  dom.kpiPop.textContent = `${pop.components.total}c / ${pop.regular_nets}n`;
  dom.kpiPopSub.textContent = "";

  dom.kpiWall.textContent = `${wallMs.toFixed(2)} ms`;
  if (res.wa) {
    dom.kpiWallSub.textContent = `WA_${Math.round(res.wa.gamma)}: ${formatNumber(res.wa.objective, 0)} DBU`;
  } else {
    dom.kpiWallSub.textContent = `${wallMs.toFixed(1)} ms`;
  }
}

function updateKpisFailure(res, wallMs) {
  dom.kpiHpwl.textContent = "HALTED";
  dom.kpiHpwlSub.textContent = `stage: ${res.stage}`;
  dom.kpiSteiner.textContent = "--";
  dom.kpiSteinerSub.textContent = "fix diagnostic to evaluate";
  dom.kpiDensity.textContent = "--";
  dom.kpiDensitySub.textContent = "cross-check gate";
  dom.kpiCardRudy.classList.remove("is-hotspot-alert");
  dom.kpiRudy.textContent = "--";
  dom.kpiRudySub.textContent = "cross-check gate";
  if (res.layout) {
    const comps = res.layout.components.length;
    const regNets = res.layout.nets.filter((n) => n.kind === "regular").length;
    dom.kpiPop.textContent = `${comps} / ${regNets}`;
    dom.kpiPopSub.textContent = `${res.layout.pins.length} parsed top-level pins`;
  } else {
    dom.kpiPop.textContent = "--";
    dom.kpiPopSub.textContent = "parse halted";
  }
  dom.kpiWall.textContent = `${wallMs.toFixed(2)} ms`;
  dom.kpiWallSub.textContent = `${res.diagnostics.length} diagnostic(s)`;
}

function renderDiagnosticsBanner(res) {
  const diags = res.diagnostics || [];
  if (!diags.length) {
    dom.diagBanner.classList.add("is-hidden");
    return;
  }
  const d = diags[0];
  const sp = d.span;
  const preset = PRESETS.find((p) => p.id === state.presetId);
  const canAutoRepair =
    preset &&
    preset.repairFrom &&
    preset.repairTo &&
    dom.editorDef.value.includes(preset.repairFrom);

  let snippetHtml = "";
  if (sp && sp.snippet) {
    const linePrefix = `${String(sp.line).padStart(3, " ")} | `;
    let formattedLine = escapeHtml(sp.snippet);
    if (sp.token && sp.snippet.includes(sp.token)) {
      const escapedTok = escapeHtml(sp.token);
      formattedLine = formattedLine.replace(
        escapedTok,
        `<span class="diag-token-mark">${escapedTok}</span>`
      );
    }
    snippetHtml = `<pre class="diag-snippet">${escapeHtml(linePrefix)}${formattedLine}</pre>`;
  }

  const locLabel = sp
    ? `${d.source.toUpperCase()} 5.8 · line ${sp.line}, col ${sp.column} (bytes ${sp.start}..${sp.end})`
    : `${d.source.toUpperCase()} · ${d.subject}`;

  dom.diagBanner.classList.remove("is-hidden");
  dom.diagBanner.innerHTML = `
    <div class="diag-header">
      <span class="diag-badge">DIAGNOSTIC [${escapeHtml(d.code)}] · ${escapeHtml(locLabel)}</span>
      <div class="diag-actions">
        ${
          sp
            ? `<button type="button" id="btn-jump-span" class="btn btn-red btn-sm">Select Span in ${escapeHtml(
                d.source.toUpperCase()
              )} 5.8</button>`
            : ""
        }
        ${
          canAutoRepair
            ? `<button type="button" id="btn-repair-mismatch" class="btn btn-cyan btn-sm">Repair (${escapeHtml(
                preset.repairFrom
              )} -> ${escapeHtml(preset.repairTo)}) &amp; Evaluate</button>`
            : ""
        }
      </div>
    </div>
    <p class="diag-message">${escapeHtml(d.message)}</p>
    ${snippetHtml}
  `;

  const jumpBtn = document.getElementById("btn-jump-span");
  if (jumpBtn && sp) {
    jumpBtn.addEventListener("click", () => {
      const targetTab = d.source === "lef" ? "lef" : "def";
      switchTab(targetTab);
      const editor = targetTab === "lef" ? dom.editorLef : dom.editorDef;
      editor.focus();
      editor.setSelectionRange(sp.start, Math.max(sp.end, sp.start + 1));
      const approxLineHeight = 17.5;
      editor.scrollTop = Math.max(0, (sp.line - 5) * approxLineHeight);
    });
  }

  const repairBtn = document.getElementById("btn-repair-mismatch");
  if (repairBtn && canAutoRepair) {
    repairBtn.addEventListener("click", () => {
      dom.editorDef.value = dom.editorDef.value.replace(preset.repairFrom, preset.repairTo);
      switchTab("def");
      evaluateInWasm();
    });
  }
}

/* --- Color Scales (Pure 11-token nocturnal palette stops, zero olive sRGB midpoints) --- */

function densityColor(u) {
  if (u <= 0.001) return "rgba(16, 20, 27, 0.35)";
  const clamped = Math.min(1.15, Math.max(0, u));
  if (clamped < 0.5) {
    const t = clamped / 0.5;
    return `rgba(42, 168, 176, ${(0.12 + 0.30 * t).toFixed(3)})`;
  }
  if (clamped < 0.85) {
    const t = (clamped - 0.5) / 0.35;
    return `rgba(255, 160, 40, ${(0.24 + 0.30 * t).toFixed(3)})`;
  }
  const t = Math.min(1, (clamped - 0.85) / 0.3);
  return `rgba(255, 77, 77, ${(0.52 + 0.24 * t).toFixed(3)})`;
}

function rudyColor(ratio) {
  if (ratio == null) return "rgba(255, 77, 77, 0.68)";
  if (ratio <= 0.001) return "rgba(16, 20, 27, 0.30)";
  if (ratio < 0.55) {
    const t = ratio / 0.55;
    return `rgba(62, 224, 232, ${(0.10 + 0.26 * t).toFixed(3)})`;
  }
  if (ratio < 1.0) {
    const t = (ratio - 0.55) / 0.45;
    return `rgba(255, 160, 40, ${(0.24 + 0.30 * t).toFixed(3)})`;
  }
  const t = Math.min(1, (ratio - 1.0) / 0.35);
  return `rgba(255, 77, 77, ${(0.56 + 0.24 * t).toFixed(3)})`;
}

function layerColor(layerIndex, isSpecial) {
  if (isSpecial) return "rgba(141, 151, 165, 0.42)";
  const palette = ["#2aa8b0", "#ffa028", "#3ee0e8", "#cc7d1a"];
  if (layerIndex == null) return "#3ee0e8";
  return palette[layerIndex % palette.length];
}

/* --- SVG Die Viewport Renderer --- */

function svgEl(tag, attrs = {}) {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v != null) el.setAttribute(k, String(v));
  }
  return el;
}

function renderDieViewport(res) {
  const svg = dom.dieSvg;
  while (svg.firstChild) svg.removeChild(svg.firstChild);

  const layout = res && res.layout;
  if (!layout || !layout.die) {
    dom.dieDimensionsTag.textContent = "no die geometry";
    const msg = svgEl("text", {
      x: BASE_VIEW_W / 2,
      y: BASE_VIEW_H / 2,
      fill: "#ff4d4d",
      "text-anchor": "middle",
      "font-family": "monospace",
      "font-size": 14
    });
    msg.textContent = "DIE VIEWPORT UNAVAILABLE: FIX SYNTAX ERROR IN LEF/DEF BUFFER";
    svg.appendChild(msg);
    return;
  }

  const die = layout.die;
  const dbuPerUm = layout.def_dbu_per_micron || 1000;
  const dieW = Math.max(1, die.x1 - die.x0);
  const dieH = Math.max(1, die.y1 - die.y0);
  dom.dieDimensionsTag.textContent = `${layout.design} · ${(dieW / dbuPerUm).toFixed(1)} x ${(
    dieH / dbuPerUm
  ).toFixed(1)} um (${dieW} x ${dieH} DBU)`;

  const padLeft = 58;
  const padRight = 32;
  const padTop = 30;
  const padBottom = 42;
  const availW = BASE_VIEW_W - padLeft - padRight;
  const availH = BASE_VIEW_H - padTop - padBottom;
  const scale = Math.min(availW / dieW, availH / dieH);
  const drawnW = dieW * scale;
  const drawnH = dieH * scale;
  const originX = padLeft + (availW - drawnW) * 0.5;
  const originY = padTop + (availH - drawnH) * 0.5;

  const sx = (x) => originX + (x - die.x0) * scale;
  const sy = (y) => originY + (die.y1 - y) * scale;

  // Arrowhead defs
  const defs = svgEl("defs");
  const marker = svgEl("marker", {
    id: "wa-arrow",
    viewBox: "0 0 10 10",
    refX: "8.5",
    refY: "5",
    markerWidth: "6",
    markerHeight: "6",
    orient: "auto-start-reverse"
  });
  marker.appendChild(svgEl("path", { d: "M 0 1.2 L 9 5 L 0 8.8 z", fill: "#ffa028" }));
  defs.appendChild(marker);
  svg.appendChild(defs);

  // Outer die backing
  svg.appendChild(
    svgEl("rect", {
      x: originX,
      y: originY,
      width: drawnW,
      height: drawnH,
      fill: "#10141b",
      stroke: "#232a36",
      "stroke-width": 1.5
    })
  );

  // Precompute placed fixed-macro & I/O-pin exclusion boxes plus foreground cell/macro/pin labels
  // so G-cell bin utilization text never intersects macro borders or foreground instance names.
  const fixedMacroBoxes = [];
  const ioPinBoxes = [];
  const fgLabelBoxes = [];
  const gLabels = svgEl("g", {
    "data-layer": "labels",
    "pointer-events": "none",
    "paint-order": "stroke",
    stroke: "#0b0e13",
    "stroke-width": 3.5,
    "stroke-linejoin": "round",
    "stroke-linecap": "round",
    style: "paint-order: stroke fill;"
  });

  function boxesIntersect(a, b) {
    return a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0;
  }

  if (state.overlays.cells) {
    for (const comp of layout.components || []) {
      if (!comp.placed) continue;
      const rx = sx(comp.x);
      const ry = sy(comp.y + comp.height);
      const rw = Math.max(2, comp.width * scale);
      const rh = Math.max(2, comp.height * scale);
      const isBlock = comp.macro_class === "block";
      const isUnknown = !comp.known_macro;
      const isFixed = comp.status === "fixed";

      if (isBlock || isFixed) {
        fixedMacroBoxes.push({ x0: rx - 4, y0: ry - 4, x1: rx + rw + 4, y1: ry + rh + 4 });
      }

      if (rw >= 26 && rh >= 14) {
        const shortName = isUnknown ? `? ${comp.model}` : comp.name.replace(/^u_/, "");
        const dispText =
          shortName.length > Math.floor(rw / 5.4)
            ? shortName.slice(0, Math.max(3, Math.floor(rw / 5.8)))
            : shortName;
        const fontSize = isBlock ? 11 : 9.2;
        const lx = rx + rw * 0.5;
        const ly = ry + rh * 0.5 + 3.5;
        const label = svgEl("text", {
          x: lx,
          y: ly,
          fill: isUnknown ? "#ff4d4d" : isBlock ? "#ffa028" : "#c6cdd6",
          "font-family": "monospace",
          "font-size": fontSize,
          "font-weight": isBlock || isUnknown ? "700" : "600",
          "text-anchor": "middle"
        });
        label.textContent = dispText;
        gLabels.appendChild(label);

        const estW = dispText.length * (fontSize * 0.62);
        fgLabelBoxes.push({
          x0: lx - estW * 0.5 - 3,
          y0: ly - fontSize - 1,
          x1: lx + estW * 0.5 + 3,
          y1: ly + 3
        });
      }
    }

    for (const pin of layout.pins || []) {
      if (!pin.placed) continue;
      const b = pin.bbox || [pin.x - 120, pin.y - 120, pin.x + 120, pin.y + 120];
      const px = sx(b[0]);
      const py = sy(b[3]);
      const pw = Math.max(7, (b[2] - b[0]) * scale);
      const ph = Math.max(7, (b[3] - b[1]) * scale);
      const pColor = pin.use === "clock" ? "#ffa028" : "#3ee0e8";

      ioPinBoxes.push({ x0: px - 3, y0: py - 3, x1: px + pw + 3, y1: py + ph + 3 });

      const lx = px + pw * 0.5;
      const ly = py - 4;
      const pLbl = svgEl("text", {
        x: lx,
        y: ly,
        fill: pColor,
        "font-family": "monospace",
        "font-size": 9.5,
        "font-weight": "700",
        "text-anchor": "middle"
      });
      pLbl.textContent = pin.name;
      gLabels.appendChild(pLbl);

      const estW = pin.name.length * 6.0;
      fgLabelBoxes.push({
        x0: lx - estW * 0.5 - 3,
        y0: ly - 10,
        x1: lx + estW * 0.5 + 3,
        y1: ly + 3
      });
    }
  }

  // 1. Heatmap Bins (RUDY or Bin Density)
  const report = res.metrics_report;
  if (report && (state.overlays.rudy || state.overlays.density)) {
    const gBins = svgEl("g", { "data-layer": "bins" });
    const cols = report.grid.columns;
    const rows = report.grid.rows;
    const widths = report.grid.bin_width;
    const heights = report.grid.bin_height;
    const utils = report.density.utilization;
    const hDem = report.rudy.horizontal_demand;
    const vDem = report.rudy.vertical_demand;
    const hSup = report.rudy.horizontal_supply;
    const vSup = report.rudy.vertical_supply;

    let yCursor = die.y0;
    for (let ry = 0; ry < rows; ry++) {
      const bh = heights[ry];
      let xCursor = die.x0;
      for (let cx = 0; cx < cols; cx++) {
        const bw = widths[cx];
        const idx = ry * cols + cx;
        const util = utils[idx] || 0;
        const rH = hSup[idx] > 0 ? hDem[idx] / hSup[idx] : hDem[idx] > 0 ? null : 0;
        const rV = vSup[idx] > 0 ? vDem[idx] / vSup[idx] : vDem[idx] > 0 ? null : 0;
        const peakR =
          rH === null || rV === null ? null : Math.max(rH || 0, rV || 0);

        const useRudy = state.overlays.rudy;
        const fill = useRudy ? rudyColor(peakR) : densityColor(util);
        const isOverflow = useRudy && (peakR === null || peakR > 1.0);

        const binX = sx(xCursor);
        const binY = sy(yCursor + bh);
        const binW = bw * scale;
        const binH = bh * scale;

        const rect = svgEl("rect", {
          x: binX,
          y: binY,
          width: binW,
          height: binH,
          fill,
          stroke: isOverflow ? "rgba(255, 77, 77, 0.85)" : "rgba(35, 42, 54, 0.65)",
          "stroke-width": isOverflow ? 1.4 : 0.7
        });

        const hText = rH === null ? "INF" : `${(rH * 100).toFixed(0)}%`;
        const vText = rV === null ? "INF" : `${(rV * 100).toFixed(0)}%`;
        attachInspect(
          rect,
          `BIN (${cx}, ${ry}) [${xCursor}..${xCursor + bw}, ${yCursor}..${yCursor + bh} DBU] · Density ${(
            util * 100
          ).toFixed(1)}% · RUDY H ${hText} / V ${vText}`
        );
        gBins.appendChild(rect);

        if (cols <= 8 && binW > 38 && binH > 24) {
          const valText = useRudy
            ? peakR === null
              ? "INF"
              : peakR > 0.02
              ? `${peakR.toFixed(2)}x`
              : ""
            : util > 0.02
            ? `${Math.round(util * 100)}%`
            : "";
          if (valText) {
            const lblX = binX + 5;
            const lblY = binY + 11;
            const estW = valText.length * 5.6;
            const lblBox = { x0: lblX - 2, y0: lblY - 9, x1: lblX + estW + 2, y1: lblY + 2 };
            const hitsMacro = fixedMacroBoxes.some((mb) => boxesIntersect(lblBox, mb));
            const hitsPin = ioPinBoxes.some((pb) => boxesIntersect(lblBox, pb));
            const hitsFgText = fgLabelBoxes.some((tb) => boxesIntersect(lblBox, tb));
            if (!hitsMacro && !hitsPin && !hitsFgText) {
              const lbl = svgEl("text", {
                x: lblX,
                y: lblY,
                fill: isOverflow ? "#ff4d4d" : "#c6cdd6",
                opacity: "0.55",
                "font-family": "monospace",
                "font-size": 9,
                "text-anchor": "start",
                "pointer-events": "none"
              });
              lbl.textContent = valText;
              gBins.appendChild(lbl);
            }
          }
        }

        xCursor += bw;
      }
      yCursor += bh;
    }
    svg.appendChild(gBins);
  }

  // 2. Placement Rows
  if (layout.rows && layout.rows.length) {
    const gRows = svgEl("g", { "data-layer": "rows" });
    for (const row of layout.rows) {
      gRows.appendChild(
        svgEl("rect", {
          x: sx(row.x0),
          y: sy(row.y1),
          width: (row.x1 - row.x0) * scale,
          height: (row.y1 - row.y0) * scale,
          fill: "none",
          stroke: "rgba(141, 151, 165, 0.22)",
          "stroke-dasharray": "3 3",
          "stroke-width": 0.9,
          "pointer-events": "none"
        })
      );
    }
    svg.appendChild(gRows);
  }

  // 3. Cells & Top-Level I/O Pin Pads (labels rendered in foreground gLabels layer on top of wires & WA vectors)
  if (state.overlays.cells) {
    const gCells = svgEl("g", { "data-layer": "cells" });
    for (const comp of layout.components) {
      if (!comp.placed) continue;
      const rx = sx(comp.x);
      const ry = sy(comp.y + comp.height);
      const rw = Math.max(2, comp.width * scale);
      const rh = Math.max(2, comp.height * scale);

      const isBlock = comp.macro_class === "block";
      const isUnknown = !comp.known_macro;
      const isFixed = comp.status === "fixed";

      let fill = "rgba(22, 27, 36, 0.86)";
      let stroke = "#3ee0e8";
      let dash = null;
      if (isUnknown) {
        fill = "rgba(255, 77, 77, 0.22)";
        stroke = "#ff4d4d";
        dash = "4 2";
      } else if (isBlock) {
        fill = "#10141b";
        stroke = "#cc7d1a";
      } else if (isFixed) {
        fill = "rgba(35, 42, 54, 0.90)";
        stroke = "#8d97a5";
      }

      const cellRect = svgEl("rect", {
        x: rx,
        y: ry,
        width: rw,
        height: rh,
        fill,
        stroke,
        "stroke-width": isUnknown || isBlock ? 1.8 : 1.2,
        "stroke-dasharray": dash
      });

      const gradInfo = comp.wa_grad
        ? ` · dWA/d(x,y)=(${comp.wa_grad[0].toFixed(2)}, ${comp.wa_grad[1].toFixed(2)})`
        : "";
      attachInspect(
        cellRect,
        `CELL ${comp.name} (${comp.model}${isUnknown ? " [UNKNOWN MACRO]" : ""}) · ${comp.status.toUpperCase()} (${
          comp.x
        }, ${comp.y}) ${comp.orientation}${gradInfo}`
      );
      gCells.appendChild(cellRect);

      // Orientation corner notch
      gCells.appendChild(
        svgEl("line", {
          x1: rx,
          y1: ry + Math.min(7, rh * 0.3),
          x2: rx + Math.min(7, rw * 0.3),
          y2: ry,
          stroke,
          "stroke-width": 1,
          "pointer-events": "none"
        })
      );

      // Cell signal pins
      for (const pin of comp.pins) {
        if (pin.use === "power" || pin.use === "ground") continue;
        const pDot = svgEl("circle", {
          cx: sx(pin.x),
          cy: sy(pin.y),
          r: isBlock ? 3.0 : 2.1,
          fill: pin.use === "clock" ? "#ffa028" : "#3ee0e8",
          "pointer-events": "none"
        });
        gCells.appendChild(pDot);
      }
    }

    // Top-level I/O pin pads
    for (const pin of layout.pins) {
      if (!pin.placed) continue;
      const b = pin.bbox || [pin.x - 120, pin.y - 120, pin.x + 120, pin.y + 120];
      const px = sx(b[0]);
      const py = sy(b[3]);
      const pw = Math.max(7, (b[2] - b[0]) * scale);
      const ph = Math.max(7, (b[3] - b[1]) * scale);
      const pColor = pin.use === "clock" ? "#ffa028" : "#3ee0e8";

      const pRect = svgEl("rect", {
        x: px,
        y: py,
        width: pw,
        height: ph,
        fill: pColor,
        stroke: "#0b0e13",
        "stroke-width": 1
      });
      attachInspect(
        pRect,
        `I/O PIN ${pin.name} -> net ${pin.net} · ${(pin.direction || "io").toUpperCase()} (${Math.round(
          pin.x
        )}, ${Math.round(pin.y)}) DBU`
      );
      gCells.appendChild(pRect);
    }

    svg.appendChild(gCells);
  }

  // 4. Routed Nets & Unrouted Flylines
  if (state.overlays.nets && layout.nets) {
    const gNets = svgEl("g", { "data-layer": "nets" });
    for (const net of layout.nets) {
      const isSpecial = net.kind === "special";
      const isSelected = state.selectedNet === net.name;
      const dimmed = state.selectedNet != null && !isSelected;

      if (net.segments && net.segments.length > 0) {
        for (const seg of net.segments) {
          const pts = seg.points.map(([x, y]) => `${sx(x).toFixed(1)},${sy(y).toFixed(1)}`).join(" ");
          const stroke = isSelected ? "#c6cdd6" : layerColor(seg.layer_index, isSpecial);
          const strokeW = isSelected
            ? 3.2
            : isSpecial
            ? 1.4
            : (seg.layer_index || 0) >= 2
            ? 2.3
            : 1.9;
          const poly = svgEl("polyline", {
            points: pts,
            fill: "none",
            stroke,
            "stroke-width": strokeW,
            "stroke-linecap": "square",
            "stroke-linejoin": "miter",
            opacity: dimmed ? 0.16 : isSpecial ? 0.5 : 0.92
          });
          attachInspect(
            poly,
            `ROUTED NET ${net.name} · layer ${seg.layer} (${seg.status.toUpperCase()}, width ${seg.width_dbu} DBU)`
          );
          gNets.appendChild(poly);
        }
        for (const via of net.vias || []) {
          const vx = sx(via.x);
          const vy = sy(via.y);
          const vBox = svgEl("rect", {
            x: vx - 2.6,
            y: vy - 2.6,
            width: 5.2,
            height: 5.2,
            fill: "#0b0e13",
            stroke: isSelected ? "#c6cdd6" : "#ffa028",
            "stroke-width": 1.3,
            opacity: dimmed ? 0.18 : 0.95
          });
          attachInspect(vBox, `VIA ${via.name} on net ${net.name} at (${via.x}, ${via.y}) DBU`);
          gNets.appendChild(vBox);
        }
      } else if (!isSpecial && net.endpoints && net.endpoints.length >= 2) {
        // Draw rectilinear/star flylines from pin 0 or centroid for unrouted signal nets
        const hub = net.endpoints[0];
        for (let i = 1; i < net.endpoints.length; i++) {
          const ep = net.endpoints[i];
          const line = svgEl("line", {
            x1: sx(hub.x),
            y1: sy(hub.y),
            x2: sx(ep.x),
            y2: sy(ep.y),
            stroke: isSelected ? "#ffa028" : "rgba(62, 224, 232, 0.42)",
            "stroke-width": isSelected ? 2.4 : 1.05,
            "stroke-dasharray": isSelected ? null : "3 3",
            opacity: dimmed ? 0.1 : 1
          });
          attachInspect(line, `NET ${net.name} (${net.endpoints.length} pins, unrouted flyline)`);
          gNets.appendChild(line);
        }
      }

      // Highlight bounding box when selected in table
      if (isSelected && net.endpoints && net.endpoints.length >= 2) {
        const xs = net.endpoints.map((e) => e.x);
        const ys = net.endpoints.map((e) => e.y);
        const x0 = Math.min(...xs);
        const x1 = Math.max(...xs);
        const y0 = Math.min(...ys);
        const y1 = Math.max(...ys);
        gNets.appendChild(
          svgEl("rect", {
            x: sx(x0) - 3,
            y: sy(y1) - 3,
            width: Math.max(6, (x1 - x0) * scale + 6),
            height: Math.max(6, (y1 - y0) * scale + 6),
            fill: "rgba(255, 160, 40, 0.08)",
            stroke: "#ffa028",
            "stroke-width": 1.4,
            "stroke-dasharray": "5 3",
            "pointer-events": "none"
          })
        );
      }
    }
    svg.appendChild(gNets);
  }

  // 5. Weighted-Average Analytical Force Vectors (-grad WA)
  if (state.overlays.wa && res.wa && res.wa.max_force > 1e-9) {
    const gWa = svgEl("g", { "data-layer": "wa-vectors" });
    const maxArrowPx = Math.min(drawnW, drawnH) * 0.16;
    const norm = maxArrowPx / res.wa.max_force;

    for (const comp of layout.components) {
      if (!comp.placed || !comp.wa_force) continue;
      const [fx, fy] = comp.wa_force;
      const mag = Math.hypot(fx, fy);
      if (mag < 1e-6) continue;

      const cx = sx(comp.x + comp.width * 0.5);
      const cy = sy(comp.y + comp.height * 0.5);
      const dxPx = fx * norm;
      const dyPx = -fy * norm;

      if (Math.hypot(dxPx, dyPx) < 4) continue;

      const arrow = svgEl("line", {
        x1: cx,
        y1: cy,
        x2: cx + dxPx,
        y2: cy + dyPx,
        stroke: "#ffa028",
        "stroke-width": 2.1,
        "marker-end": "url(#wa-arrow)"
      });
      attachInspect(
        arrow,
        `WA GRADIENT ${comp.name} · dWA/dx=${comp.wa_grad[0].toFixed(3)}, dWA/dy=${comp.wa_grad[1].toFixed(
          3
        )} · descent force |F|=${mag.toFixed(3)}`
      );
      gWa.appendChild(arrow);
      gWa.appendChild(
        svgEl("circle", {
          cx,
          cy,
          r: 2.5,
          fill: "#ffa028",
          "pointer-events": "none"
        })
      );
    }
    svg.appendChild(gWa);
  }

  // 6. Axis Rulers (in microns)
  const gAxes = svgEl("g", { "data-layer": "axes", "pointer-events": "none" });
  const tickCount = 4;
  for (let i = 0; i <= tickCount; i++) {
    const frac = i / tickCount;
    const xVal = die.x0 + dieW * frac;
    const tx = sx(xVal);
    gAxes.appendChild(
      svgEl("line", {
        x1: tx,
        y1: originY + drawnH,
        x2: tx,
        y2: originY + drawnH + 5,
        stroke: "#8d97a5",
        "stroke-width": 1
      })
    );
    const xLbl = svgEl("text", {
      x: tx,
      y: originY + drawnH + 17,
      fill: "#8d97a5",
      "font-family": "monospace",
      "font-size": 10,
      "text-anchor": "middle"
    });
    xLbl.textContent = `${(xVal / dbuPerUm).toFixed(1)}um`;
    gAxes.appendChild(xLbl);

    const yVal = die.y0 + dieH * frac;
    const ty = sy(yVal);
    gAxes.appendChild(
      svgEl("line", {
        x1: originX - 5,
        y1: ty,
        x2: originX,
        y2: ty,
        stroke: "#8d97a5",
        "stroke-width": 1
      })
    );
    const yLbl = svgEl("text", {
      x: originX - 8,
      y: ty + 3.5,
      fill: "#8d97a5",
      "font-family": "monospace",
      "font-size": 10,
      "text-anchor": "end"
    });
    yLbl.textContent = `${(yVal / dbuPerUm).toFixed(1)}`;
    gAxes.appendChild(yLbl);
  }
  svg.appendChild(gAxes);

  // 7. Dedicated foreground cell, macro & I/O pin label layer (drawn above bins, wires, pins & WA vectors)
  if (state.overlays.cells && gLabels.childNodes.length > 0) {
    svg.appendChild(gLabels);
  }

  applyViewBox();
}

function attachInspect(el, text) {
  el.addEventListener("mouseenter", () => {
    dom.inspectorReadout.textContent = text;
  });
}

function renderLegend(res) {
  const items = [];
  if (state.overlays.rudy && res && res.metrics_report) {
    items.push(
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(62,224,232,0.28)"></span>RUDY &lt;0.5x</span>`,
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(255,160,40,0.48)"></span>0.6-0.95x</span>`,
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(255,77,77,0.75)"></span>&gt;1.0x overflow</span>`
    );
  } else if (state.overlays.density && res && res.metrics_report) {
    items.push(
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(42,168,176,0.32)"></span>Density &lt;50%</span>`,
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(255,160,40,0.48)"></span>50-85%</span>`,
      `<span class="legend-swatch-item"><span class="swatch-box" style="background:rgba(255,77,77,0.72)"></span>&gt;85%</span>`
    );
  }
  if (state.overlays.nets) {
    items.push(
      `<span class="legend-swatch-item"><span class="swatch-line" style="background:#2aa8b0"></span>M1</span>`,
      `<span class="legend-swatch-item"><span class="swatch-line" style="background:#ffa028"></span>M2</span>`,
      `<span class="legend-swatch-item"><span class="swatch-line" style="background:#3ee0e8"></span>M3</span>`
    );
  }
  if (state.overlays.wa) {
    items.push(
      `<span class="legend-swatch-item"><span class="swatch-line" style="background:#ffa028"></span>-&nabla;WA descent</span>`
    );
  }
  dom.heatmapLegend.innerHTML = `
    <div class="legend-items">${items.join("")}</div>
    <span>Drag to pan · wheel or +/- to zoom</span>
  `;
}

/* --- Breakdown Tables --- */

function renderNetsTable(res) {
  dom.netsTbody.innerHTML = "";
  const layoutNets = new Map();
  if (res && res.layout && res.layout.nets) {
    for (const n of res.layout.nets) layoutNets.set(n.name, n);
  }

  const items =
    (res &&
      res.metrics_report &&
      res.metrics_report.wirelength &&
      res.metrics_report.wirelength.nets &&
      res.metrics_report.wirelength.nets.items) ||
    [];

  if (!items.length) {
    dom.netsTableMeta.textContent = "No evaluated signal nets";
    dom.netsTbody.innerHTML = `<tr><td colspan="6" class="panel-meta">Resolve diagnostics to measure net HPWL and Steiner trees.</td></tr>`;
    return;
  }

  dom.netsTableMeta.textContent = `${items.length} regular signal nets ranked by HPWL`;
  for (const item of items) {
    const tr = document.createElement("tr");
    if (state.selectedNet === item.name) tr.classList.add("is-selected");
    const lNet = layoutNets.get(item.name);
    const segCount = lNet && lNet.segments ? lNet.segments.length : 0;
    const wiringBadge =
      segCount > 0
        ? `<span class="tag-method tag-routed">${segCount} seg</span>`
        : `<span class="tag-method tag-flyline">flyline</span>`;

    tr.innerHTML = `
      <td><code>${escapeHtml(item.name)}</code></td>
      <td class="num">${item.pins}</td>
      <td class="num">${formatNumber(item.hpwl, item.hpwl % 1 === 0 ? 0 : 1)}</td>
      <td class="num">${formatNumber(item.steiner, item.steiner % 1 === 0 ? 0 : 1)}</td>
      <td><span class="tag-method">${escapeHtml(item.steiner_method)}</span></td>
      <td>${wiringBadge}</td>
    `;
    tr.addEventListener("click", () => {
      state.selectedNet = state.selectedNet === item.name ? null : item.name;
      dom.btnClearNet.classList.toggle("is-hidden", state.selectedNet == null);
      renderNetsTable(state.lastResult);
      renderDieViewport(state.lastResult);
    });
    tr.addEventListener("mouseenter", () => {
      dom.inspectorReadout.textContent = `NET ${item.name} · ${item.pins} pins · HPWL ${item.hpwl} DBU · Steiner ${item.steiner} DBU (${item.steiner_method})`;
    });
    dom.netsTbody.appendChild(tr);
  }
}

function renderRudyTable(report) {
  dom.rudyTbody.innerHTML = "";
  const items = (report && report.rudy && report.rudy.hotspots && report.rudy.hotspots.items) || [];
  if (!items.length) {
    dom.rudyTableMeta.textContent = "No RUDY hotspots";
    dom.rudyTbody.innerHTML = `<tr><td colspan="5" class="panel-meta">No positive directional wire demand measured.</td></tr>`;
    return;
  }

  const shown = items.slice(0, 14);
  dom.rudyTableMeta.textContent = `Top ${shown.length} of ${report.rudy.hotspots.total} directional bins`;
  for (const h of shown) {
    const tr = document.createElement("tr");
    const ratioVal = h.ratio;
    let ratioCls = "ratio-cool";
    if (ratioVal == null || ratioVal > 1.0) ratioCls = "ratio-hot";
    else if (ratioVal >= 0.6) ratioCls = "ratio-warm";
    const ratioText = ratioVal == null ? "INF" : `${ratioVal.toFixed(3)}x`;

    tr.innerHTML = `
      <td>(${h.x}, ${h.y})</td>
      <td>${escapeHtml(h.direction)}</td>
      <td class="num">${formatNumber(h.demand, 1)}</td>
      <td class="num">${formatNumber(h.supply, 0)}</td>
      <td class="num ${ratioCls}">${ratioText}</td>
    `;
    dom.rudyTbody.appendChild(tr);
  }
}

/* --- Bounded -grad(WA) Descent Step --- */

function stepAlongNegativeWaGradient() {
  const res = state.lastResult;
  if (!res || !res.layout || !res.wa || res.wa.max_force <= 1e-9) return;
  const die = res.layout.die;
  if (!die) return;

  // Step the peak movable cell by 12% of the die span per click, snapped to a 40-DBU grid.
  const maxStepDbu = Math.min(die.x1 - die.x0, die.y1 - die.y0) * 0.12;
  const scaleFactor = maxStepDbu / res.wa.max_force;
  let defText = dom.editorDef.value;
  let movedCount = 0;

  for (const comp of res.layout.components) {
    if (!comp.placed || comp.status !== "placed" || !comp.wa_force) continue;
    const [fx, fy] = comp.wa_force;
    if (Math.hypot(fx, fy) < 1e-6) continue;

    const rawX = comp.x + fx * scaleFactor;
    const rawY = comp.y + fy * scaleFactor;
    const clampedX = Math.max(die.x0, Math.min(die.x1 - comp.width, Math.round(rawX / 40) * 40));
    const clampedY = Math.max(die.y0, Math.min(die.y1 - comp.height, Math.round(rawY / 40) * 40));

    const escapedName = comp.name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const pattern = new RegExp(
      `(-\\s+${escapedName}\\s+\\S+\\s*\\+\\s*PLACED\\s*\\(\\s*)-?\\d+\\s+-?\\d+(\\s*\\))`
    );
    if (pattern.test(defText)) {
      defText = defText.replace(pattern, `$1${clampedX} ${clampedY}$2`);
      movedCount++;
    }
  }

  if (movedCount > 0) {
    dom.editorDef.value = defText;
    state.overlays.wa = true;
    dom.ovWa.checked = true;
    evaluateInWasm();
  }
}

/* --- Pan & Zoom on SVG --- */

function applyViewBox() {
  const vb = state.viewBox;
  dom.dieSvg.setAttribute("viewBox", `${vb.x.toFixed(1)} ${vb.y.toFixed(1)} ${vb.w.toFixed(1)} ${vb.h.toFixed(1)}`);
}

function resetZoom() {
  state.viewBox = { x: 0, y: 0, w: BASE_VIEW_W, h: BASE_VIEW_H };
  applyViewBox();
}

function zoomBy(factor, centerX = BASE_VIEW_W * 0.5, centerY = BASE_VIEW_H * 0.5) {
  const vb = state.viewBox;
  const newW = Math.min(BASE_VIEW_W * 2.0, Math.max(BASE_VIEW_W * 0.2, vb.w * factor));
  const newH = Math.min(BASE_VIEW_H * 2.0, Math.max(BASE_VIEW_H * 0.2, vb.h * factor));
  const rx = (centerX - vb.x) / vb.w;
  const ry = (centerY - vb.y) / vb.h;
  state.viewBox = {
    x: centerX - rx * newW,
    y: centerY - ry * newH,
    w: newW,
    h: newH
  };
  applyViewBox();
}

function bindEvents() {
  // Build preset buttons
  for (const preset of PRESETS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "preset-btn" + (preset.fault ? " is-fault-preset" : "");
    btn.dataset.preset = preset.id;
    btn.textContent = preset.label;
    btn.addEventListener("click", () => loadPreset(preset.id));
    dom.presetButtons.appendChild(btn);
  }

  document.querySelectorAll("[data-bins]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.gridBins = Number(btn.dataset.bins);
      syncControlButtons();
      evaluateInWasm();
    });
  });

  document.querySelectorAll("[data-gamma]").forEach((btn) => {
    btn.addEventListener("click", () => {
      state.waGamma = Number(btn.dataset.gamma);
      syncControlButtons();
      evaluateInWasm();
    });
  });

  document.getElementById("btn-step-wa").addEventListener("click", stepAlongNegativeWaGradient);
  document.getElementById("btn-reset-preset").addEventListener("click", () => loadPreset(state.presetId));
  document.getElementById("btn-evaluate").addEventListener("click", evaluateInWasm);

  document.getElementById("btn-copy-active").addEventListener("click", async () => {
    const btn = document.getElementById("btn-copy-active");
    let text = dom.jsonReceipt.textContent;
    if (state.activeTab === "def") text = dom.editorDef.value;
    else if (state.activeTab === "lef") text = dom.editorLef.value;
    try {
      await navigator.clipboard.writeText(text);
      btn.textContent = "Copied";
      setTimeout(() => {
        btn.textContent = "Copy";
      }, 1100);
    } catch (_) {
      btn.textContent = "Copy";
    }
  });

  dom.btnClearNet.addEventListener("click", () => {
    state.selectedNet = null;
    dom.btnClearNet.classList.add("is-hidden");
    if (state.lastResult) {
      renderNetsTable(state.lastResult);
      renderDieViewport(state.lastResult);
    }
  });

  // Overlay toggles (Density and RUDY heatmaps share the bin fill colormap, so toggling one swaps the active heatmap)
  dom.ovCells.addEventListener("change", () => {
    state.overlays.cells = dom.ovCells.checked;
    if (state.lastResult) renderDieViewport(state.lastResult);
  });
  dom.ovNets.addEventListener("change", () => {
    state.overlays.nets = dom.ovNets.checked;
    if (state.lastResult) {
      renderDieViewport(state.lastResult);
      renderLegend(state.lastResult);
    }
  });
  dom.ovDensity.addEventListener("change", () => {
    state.overlays.density = dom.ovDensity.checked;
    if (state.overlays.density) {
      state.overlays.rudy = false;
      dom.ovRudy.checked = false;
    }
    if (state.lastResult) {
      renderDieViewport(state.lastResult);
      renderLegend(state.lastResult);
    }
  });
  dom.ovRudy.addEventListener("change", () => {
    state.overlays.rudy = dom.ovRudy.checked;
    if (state.overlays.rudy) {
      state.overlays.density = false;
      dom.ovDensity.checked = false;
    }
    if (state.lastResult) {
      renderDieViewport(state.lastResult);
      renderLegend(state.lastResult);
    }
  });
  dom.ovWa.addEventListener("change", () => {
    state.overlays.wa = dom.ovWa.checked;
    if (state.lastResult) {
      renderDieViewport(state.lastResult);
      renderLegend(state.lastResult);
    }
  });

  // Tabs
  document.querySelectorAll(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  // Cmd/Ctrl+Enter inside code editors
  for (const ed of [dom.editorDef, dom.editorLef]) {
    ed.addEventListener("input", updateEditorMeta);
    ed.addEventListener("keydown", (ev) => {
      if ((ev.metaKey || ev.ctrlKey) && ev.key === "Enter") {
        ev.preventDefault();
        evaluateInWasm();
      }
    });
  }

  // Zoom & Pan controls
  document.getElementById("btn-zoom-in").addEventListener("click", () => zoomBy(0.78));
  document.getElementById("btn-zoom-out").addEventListener("click", () => zoomBy(1.28));
  document.getElementById("btn-zoom-fit").addEventListener("click", resetZoom);

  dom.dieSvg.addEventListener(
    "wheel",
    (ev) => {
      ev.preventDefault();
      const rect = dom.dieSvg.getBoundingClientRect();
      const fx = (ev.clientX - rect.left) / Math.max(1, rect.width);
      const fy = (ev.clientY - rect.top) / Math.max(1, rect.height);
      const cx = state.viewBox.x + fx * state.viewBox.w;
      const cy = state.viewBox.y + fy * state.viewBox.h;
      zoomBy(ev.deltaY < 0 ? 0.85 : 1.18, cx, cy);
    },
    { passive: false }
  );

  dom.dieSvg.addEventListener("mousedown", (ev) => {
    if (ev.button !== 0) return;
    state.drag = {
      startX: ev.clientX,
      startY: ev.clientY,
      vbX: state.viewBox.x,
      vbY: state.viewBox.y
    };
  });

  window.addEventListener("mousemove", (ev) => {
    if (!state.drag) return;
    const rect = dom.dieSvg.getBoundingClientRect();
    const dx = ((ev.clientX - state.drag.startX) / Math.max(1, rect.width)) * state.viewBox.w;
    const dy = ((ev.clientY - state.drag.startY) / Math.max(1, rect.height)) * state.viewBox.h;
    state.viewBox.x = state.drag.vbX - dx;
    state.viewBox.y = state.drag.vbY - dy;
    applyViewBox();
  });

  window.addEventListener("mouseup", () => {
    state.drag = null;
  });
}

document.addEventListener("DOMContentLoaded", () => {
  initDomRefs();
  bindEvents();
  initWorker();
  const params = new URLSearchParams(window.location.search);
  const initialPreset = params.get("preset") || PRESETS[0].id;
  loadPreset(initialPreset);
  if (params.get("bins")) {
    const b = Number(params.get("bins"));
    if ([4, 8, 16].includes(b)) {
      state.gridBins = b;
      syncControlButtons();
      evaluateInWasm();
    }
  }
});
