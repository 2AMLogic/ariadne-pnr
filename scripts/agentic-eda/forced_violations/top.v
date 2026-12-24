module top(input a, input b, output y, output z);
  INV_X1 u1 (.A(a), .ZN(n1));
  INV_X1 u2 (.A(n1), .ZN(y));
  INV_X1 u3 (.A(b), .ZN(n3));
  INV_X1 u4 (.A(b), .ZN(n4));
  NAND2_X1 u5 (.A(n3), .B(n4), .ZN(z));
endmodule
