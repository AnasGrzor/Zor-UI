.text
    li t0, 3              # First multiple
    li t1, 33             # Stop before this multiple

print_multiple:
    li a0, 1              # Print integer
    mv a1, t0
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    addi t0, t0, 3
    bne t0, t1, print_multiple

    li a0, 10             # Exit
    ecall
