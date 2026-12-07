.text
    li t0, 5              # Current factor
    li t1, 1              # Running product

multiply_factor:
    mul t1, t1, t0
    addi t0, t0, -1
    bne t0, zero, multiply_factor

    li a0, 1              # Print 5!
    mv a1, t1
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    li a0, 10             # Exit
    ecall
