.data
odd_numbers: .word 0, 0, 0, 0, 0, 0, 0, 0, 0, 0

.text
    la t0, odd_numbers    # Address of the next word
    li t1, 1              # First odd number
    li t2, 21             # Stop before this number

store_odd:
    sw t1, 0(t0)
    addi t0, t0, 4        # Move to the next 32-bit word
    addi t1, t1, 2
    bne t1, t2, store_odd

    li a0, 10             # Exit and inspect the Data segment
    ecall
