.data
numbers: .word 0, 0, 0, 0, 0, 0, 0, 0, 0, 0

.text
    la t0, numbers        # Address of the next word
    li t1, 1              # Value to store
    li t2, 11             # Stop after storing 10

store_number:
    sw t1, 0(t0)
    addi t0, t0, 4
    addi t1, t1, 1
    bne t1, t2, store_number

    la t0, numbers        # Return to the first word
    li t1, 10             # Number of words to load
    li t3, 0              # Running sum

load_and_add:
    lw t4, 0(t0)
    add t3, t3, t4
    addi t0, t0, 4
    addi t1, t1, -1
    bne t1, zero, load_and_add

    li a0, 1              # Print the sum
    mv a1, t3
    ecall
    li a0, 11             # Print newline
    li a1, 10
    ecall
    li a0, 10             # Exit
    ecall
