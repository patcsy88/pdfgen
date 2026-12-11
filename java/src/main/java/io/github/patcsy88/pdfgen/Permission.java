package io.github.patcsy88.pdfgen;

import java.util.EnumSet;
import java.util.Set;

/**
 * One right a reader grants to whoever opened an encrypted file with the user password, for
 * {@link PdfDocument#setEncryption(String, String, Set)}. A set of them is the permissions; the owner password opens
 * the file with every right. Each is a bit of the {@code /P} entry of the file. They are a request that a reader
 * honours or not, not enforcement: the password is the protection. {@link #ACCESSIBILITY} has no effect: PDF 2.0
 * requires that bit set, so it is always granted and a set with it and a set without it give the same file. The
 * permissions are <em>restricted</em> when any of the other seven is missing, and a restricted set needs an owner
 * password that differs from the user password. The ids match the C ABI {@code PDFGEN_PERM_*} values.
 */
public enum Permission {
    /** Print (P bit 3). */
    PRINT(1),
    /** Change the content (P bit 4). */
    MODIFY(2),
    /** Copy or extract text and graphics (P bit 5). */
    COPY(4),
    /** Add or change annotations (P bit 6). */
    ANNOTATE(8),
    /** Fill in form fields (P bit 9). */
    FILL_FORMS(16),
    /**
     * Extract text for assistive technology (P bit 10). It has no effect: PDF 2.0 deprecates the bit and requires every
     * file to set it, so it is always granted, whether or not it is in the set. It stays so that the ids match the C
     * ABI.
     */
    ACCESSIBILITY(32),
    /** Insert, rotate or delete pages (P bit 11). */
    ASSEMBLE(64),
    /** Print a faithful copy, with {@link #PRINT} (P bit 12). */
    PRINT_HQ(128);

    /** Every flag: the C ABI {@code PDFGEN_PERM_ALL}. */
    static final int ALL = 255;

    final int id;

    Permission(int id) {
        this.id = id;
    }

    /** The permissions whose bits are set in {@code mask}. */
    static Set<Permission> ofMask(int mask) {
        EnumSet<Permission> set = EnumSet.noneOf(Permission.class);
        for (Permission p : values()) {
            if ((mask & p.id) != 0) {
                set.add(p);
            }
        }
        return set;
    }

    /**
     * Every permission: the default of {@link PdfDocument#setEncryption(String, String)}. Not restricted: see
     * {@link PdfDocument#setEncryption(String, String, Set)}.
     */
    public static Set<Permission> all() {
        return EnumSet.allOf(Permission.class);
    }
}
