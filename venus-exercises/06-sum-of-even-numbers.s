.text
    li t0, 2              # Current even number
    li t1, 22             # Stop before this number
    li t2, 0              # Running sum

sum_even:
    add t2, t2, t0
    addi t0, t0, 2
    bne t0, t1, sum_even

    li a0, 1              # Print the sum
    mv a1, t2
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    li a0, 10             # Exit
    ecall
