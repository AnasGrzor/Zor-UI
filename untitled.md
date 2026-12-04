# Practice question: City Hospital

&gt; A hospital stores its data in four tables:

&gt;

&gt; - **Department**: DeptID, DeptName, Floor

&gt; - **Doctor**: DoctorID, DoctorName, DeptID

&gt; - **Patient**: PatientID, PatientName, City

&gt; - **Appointment**: AppointmentID, DoctorID, PatientID, AppointDate, Fee

&gt;

&gt; **Tasks:**

&gt; 1. Create the four tables with appropriate keys and relationships.

&gt; 2. Insert the data given below.

&gt; 3. Verify the inserted data.

&gt; 4. Perform ETL to load the data into a warehouse using **DimDoctor**, **DimPatient** and **AppointmentFact**.

&gt;    - **Extract:** combine the required data from the source tables using joins.

&gt;    - **Transform:** convert doctor names to uppercase, add a fee category (`High` if Fee ≥ 3500, otherwise `Normal`), and calculate the fee including 15% tax.

&gt;    - **Load:** load the transformed data into the dimension and fact tables.

&gt; 5. Show all doctors with their appointments, including doctors who have none.

&gt; 6. Find the doctors who have no appointments.

&gt; 7. Using the warehouse tables, show the total fee per department and per patient city.

## Data

**Department**

| DeptID | DeptName | Floor |

|---|---|---|

| 1 | Cardiology | 3 |

| 2 | Neurology | 2 |

| 3 | Pediatrics | 1 |

**Doctor**

| DoctorID | DoctorName | DeptID |

|---|---|---|

| 11 | Dr. Ahmed | 1 |

| 12 | Dr. Sana | 2 |

| 13 | Dr. Bilal | 1 |

| 14 | Dr. Hina | 3 |

**Patient**

| PatientID | PatientName | City |

|---|---|---|

| 201 | Ali | Karachi |

| 202 | Zara | Lahore |

| 203 | Omar | Karachi |

| 204 | Maria | Islamabad |

**Appointment**

| AppointmentID | DoctorID | PatientID | AppointDate | Fee |

|---|---|---|---|---|

| 1 | 11 | 201 | 2026-11-01 | 3000 |

| 2 | 11 | 202 | 2026-11-02 | 3000 |

| 3 | 12 | 201 | 2026-11-03 | 4000 |

| 4 | 13 | 203 | 2026-11-04 | 3500 |

| 5 | 12 | 204 | 2026-11-05 | 4000 |

| 6 | 11 | 203 | 2026-11-06 | 3000 |

Set a timer like it's a real exam. When you're done, or stuck at any point, send me your code (or where you got stuck) and I'll review it.