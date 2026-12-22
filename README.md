---
title: Schwartz Quartet

---

---
title: Study tools
tags: [onboarding]

---

>[!Caution]
>Currently Under Developing

# Schwartz Quartet

Schwartz Quartet is a Lightweight Workspace. Built with Rust, a built-in browser and useful tools for studying and daily tasks in one single app. Our primary goal is lightweight, low-RAM usage, focused on studying, and privacy.

Schwartz Quartet คือโปรแกรมพื้นที่ทำงานเพื่อการเรียนขนาดเบา พัฒนาด้วยภาษา Rust พร้อมเบราว์เซอร์และเครื่องมือในตัวแอปสำหรับการศึกษาและการทํางานในชีวิตประจําวัน จุดประสงค์หลักคือ เบา ใช้หน่วยความจำต่ำ การเรียน และความเป็นส่วนตัว

## Table of contents
-[Installation](#Installation)
-[Browser](#Browser)
-[Study Focus Mode](#Study-Focus-Mode)
-[Adblock](#Adblock)
-[Phishing & Malware Protection](#Phishing-and-Malware-Protection)
-[Workspace](#Workspace)
-[Tools](#Tools)
-[Credit](#Credit)

# Installation
By install, you can install directly from our `Github`, and open our program inside your personal machine.
>[!Note]
>The program will download `pdfium` automatically after no pdfium found.


---

# Browser

Built-in Browser inside app, and built-in adblocker and phishing blackklist for quality research and study, our browser offer `Google` and `DuckDuckGo` search engine. We recommend to use `DuckDuckGo` for privacy travel website

---

# Study Focus Mode
**Study Focus Mode** is a feature. Designed specifically for research without get distraction.

**Study Focus Mode** เป็นฟีเจอร์ ที่ออกแบบมาเพื่อการค้นคว้าโดยไม่มีการรบกวน

- ## Blocking Short-content Website and Adult/NSFW Website.
Blocks distracting platforms from researching without lower your research quality.

ปิดกั้นแพลตฟอร์มที่ทำให้เสียสมาธิจากการค้นคว้าโดยไม่ให้คุณภาพการค้นคว้าของคุณลดลง

:::success
>[!Note]
>except Youtube, so you can indulge Youtube is for lecture video.
>ยกเว้น Youtube, ดังนั้นคุณสามารถดื่มด่ำกับคลิปวิดีโอการบรรยายหรือการเรียน

>[!Tip]

>:::success
>Pressing  <kbd>Focus</kbd>  Top Right in browser to turn off `Study Focus Mode`.
>
>กดที่ <kbd>Focus</kbd> ขวาบนในเบราว์เซอร์เพื่อปิด `Study Focus Mode`
:::success

>At your favor, indeed.

>- Top-Right
>    - There is a Button to Exit `Study Focus Mode`.
>    - Indeed, simple.
:::

### List
1. TikTok, Instagram, X, Reddit, Twitch, and Youtube Short
2. Adult/NSFW domain
### รายการ
1. TikTok, Instagram, X, Reddit, Twitch, และ Youtube Short
2. เว็บผู้ใหญ่และ NSFW

- ## SPA-Aware Interception
Techniques for intercepting web operations by Hooks directly into WebView2 `WebResourceRequested` and `SourceChanged` events (catching client-side route transitions that traditional `hosts-`file blockers miss.)

เทคนิคการดักจับการทํางานเว็บโดยดึง WebView2 `WebResourceRequested` และ `SourceChanged` มาตรงๆ (ซึ่งการบล็อกระดับไฟล์ `hosts` ทั่วไปทำไม่ได้)

- ## Zero-Overhead Rust Engine 
Uses in-memory `O(1)` 64-bit domain hashes (`ArcSwap` lock-free reads on the UI thread) and supports custom domain lists via `filters/study-focus-custom.txt`.

ประมวลผลในหน่วยความจำด้วย 64-bit Hash แบบ `O(1)` ไร้การจองหน่วยความจำซ้ำ (Lock-free บน UI Thread) พร้อมรองรับไฟล์รายการโดเมนเพิ่มเติมผ่าน `filters/study-focus-custom.txt`

---

# Adblock
Block Ad efficiently by `adblock-rust`&`EasyList`, video, music, and creator streaming platforms are exempt from blocking.

ปิดกั้นโฆษณาอย่างมีประสิทธิภาพโดย `adblock-rust`&`EasyList` แต่คลิปวิดีโอ เพลง และการถ่ายทอดสดจะถือว่าเป็นข้อยกเว้น

---

# Phishing and Malware Protection

:::info
:information_source: Info
>[!Important]
>**Phishing & Malware Protection** is a built-in, highest-priority security layer checked before Study Focus Mode and Adblock. 
>
>**Phishing & Malware Protection** คือระบบป้องกันความปลอดภัยในตัวที่มีลำดับความสำคัญสูงสุด โดยจะตรวจสอบก่อน Study Focus Mode และ Adblock ทั้งในระดับ Network Request และ Popup (WebResourceRequested & NewWindowRequested)
:::


Protects you from phishing and malware links directly inside the browser engine using compact `O(1)` 64-bit hashes. Automatically fetches the live `URLhaus` feed in the background every 24 hours (offline-safe), and also supports local `PhishTank` and custom domain blocklists in `filters/`.

ช่วยปกป้องคุณจากลิงก์ฟิชชิงและมัลแวร์ในเอนจินเบราว์เซอร์โดยตรงด้วย 64-bit Hash แบบ `O(1)` โดยจะอัปเดตบัญชีดำจาก `URLhaus` อัตโนมัติในเบื้องหลังทุก 24 ชั่วโมง (ใช้งานแบบออฟไลน์ได้จากไฟล์แคช) และรองรับการเพิ่มไฟล์ `PhishTank`  `filters/`


---

# Workspace
**Workspace** is your personal study corner-choose how you study, write notes, build mindmaps, with limitless creativity and organize ideas in one lightweight place. It combines two modes powered by the same Rust engine (rstar R-Tree + loro CRDT + iroh P2P): Note (.note) for handwriting and PDF, and Work (.work) for infinite-grid mind maps and planning.

**Workspace** คือมุมอ่านหนังสือส่วนตัวที่คุณเลือกจัดได้ตามใจ ทั้งเรียน จดโน้ต สร้าง Mind Map และจัดระเบียบไอเดียอย่างไร้ขีดจำกัดในที่เดียวที่เบาเครื่อง โดยรวม 2 โหมดบนเอนจิน Rust ชุดเดียวกัน (rstar R-Tree + loro CRDT + iroh P2P): Note (.note) สำหรับจดลายมือและ PDF และ Work (.work) สำหรับกระดานกริดไร้ขอบเขตและการวางแผน

---

## Note
**Note** is a Lightweight digital notebook for handwriting in PDF inside `workspace`. Renders PDFs natively via `PDFium` with smooth vector ink. Our Note offer a different of just a regular Notebook. A new experince, where you can Noting and Research without interruption.

**Note** คือสมุดจดดิจิทัลขนาดเบาสำหรับจดด้วยลายมือและเขียนบนไฟล์ PDF ภายใน `Workspace` เรนเดอร์ PDF แบบเนทีฟผ่าน `PDFium` และหมึกเวกเตอร์ที่ลื่นไหล ออกแบบมาเพื่อการเรียนและการค้นคว้าแบบไม่สะดุด

`> Not just plain Noting.`

- ### Key feature
    - #### Ai Agent
        Built-in lightweight AI assistant powered by Rust (reqwest) It understands your active .work board context and uses tool calling
        
        
        ผู้ช่วย AI ขนาดเบาในตัวแอปที่พัฒนาด้วย Rust (reqwest) สามารถอ่านบริบทของการ์ดบนกระดาน .work ที่เปิดอยู่ และใช้ Tool Calling
        
        - ##### Support Provider / ผู้ให้บริการที่รองรับ
            1.Ollama (Local)
            2.OpenAI
            3.Gemini
            4.Claude

    - #### Friend note (P2P Collaboration via `iroh` + `loro`)
        Study and annotate together without a central cloud server. and collaborate alongside the built-in Room Chat. Hosts can control joiner permissions (`Read-only` ↔ `Co-Editor`)
    --
    จดโน้ตและติวหนังสือกับเพื่อนได้แบบ P2P โดยไม่ต้องพึ่งเซิร์ฟเวอร์กลาง พร้อมระบบ Room Chat ในตัว โดย Host สามารถกำหนดสิทธิ์ผู้เข้าร่วมได้ (`Read-only` ↔ `Co-Editor`)

---

## Work
**Work** is a space for organizing ideas. Inside the work, work let you use Post-it,Link,Table,Photo,Folder,Note and And many more, creating limitless imagination for your decide. organizing and mind maps. Work offer you a collaboration with friends.

- ### Key feature
    - #### Ai Agent
        Built-in lightweight AI assistant powered by Rust (reqwest) It understands your active .work board context and uses tool calling
        
        
        ผู้ช่วย AI ขนาดเบาในตัวแอปที่พัฒนาด้วย Rust (reqwest) สามารถอ่านบริบทของการ์ดบนกระดาน .work ที่เปิดอยู่ และใช้ Tool Calling
        
        - ##### Support Provider / ผู้ให้บริการที่รองรับ
            1.Ollama (Local)
            2.OpenAI
            3.Gemini
            4.Claude

    - #### Friend note (P2P Collaboration via `iroh` + `loro`)
        Study and annotate together without a central cloud server. and collaborate alongside the built-in Room Chat. Hosts can control joiner permissions (`Read-only` ↔ `Co-Editor`)
    --
    จดโน้ตและติวหนังสือกับเพื่อนได้แบบ P2P โดยไม่ต้องพึ่งเซิร์ฟเวอร์กลาง พร้อมระบบ Room Chat ในตัว โดย Host สามารถกำหนดสิทธิ์ผู้เข้าร่วมได้ (`Read-only` ↔ `Co-Editor`)



# Tools

**Tools** is Built-in utilities accessible right from the top bar so you can calculate or arrange windows side-by-side without leaving your study flow.

**Tools** คือเครื่องมือเสริมในตัวแอปที่เรียกใช้ได้ทันทีจากแถบด้านบน ช่วยให้คำนวณและจัดวางหน้าต่างทำงานคู่กันได้โดยไม่เสียสมาธิ

- ### List Tools
    - Scientific Calculator
    - Window Pop-out / Split Workflow
    - Study Timer
    - Translate
    - Vanishing Pen

# Credit

- @Moei 
- @rawitpriudom-cmd





 
