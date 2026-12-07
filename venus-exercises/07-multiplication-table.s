.data
times_prefix: .asciiz "7 x "
equals_sign:  .asciiz " = "

.text
    li t0, 1              # Multiplier
    li t1, 11             # Stop after 7 x 10
    li t2, 7

print_row:
    li a0, 4              # Print "7 x "
    la a1, times_prefix
    ecall
    li a0, 1              # Print the multiplier
    mv a1, t0
    ecall
    li a0, 4              # Print " = "
    la a1, equals_sign
    ecall
    mul a1, t2, t0
    li a0, 1              # Print the product
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    addi t0, t0, 1
    bne t0, t1, print_row

    li a0, 10             # Exit
    ecall
