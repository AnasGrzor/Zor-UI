.text
    li t0, 50

print_count:
    li a0, 1              # Print integer
    mv a1, t0
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    beq t0, zero, done    # Include zero before stopping
    addi t0, t0, -1
    j print_count

done:
    li a0, 10             # Exit
    ecall
