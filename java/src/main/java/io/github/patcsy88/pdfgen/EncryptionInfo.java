package io.github.patcsy88.pdfgen;

import java.util.Collections;
import java.util.EnumSet;
import java.util.Set;

/**
 * The encryption of a document, as {@link PdfDocument#getEncryption()} reads it. The passwords are not part of it: the
 * library never hands a password back.
 *
 * @param enabled whether {@link PdfDocument#render()} encrypts the file (AES-256)
 * @param permissions what {@link PdfDocument#setEncryption(String, String, Set)} was given, so
 *     {@link Permission#ACCESSIBILITY} is in the set only if it was passed (it has no effect either way); empty when
 *     encryption is off. An unmodifiable copy.
 */
public record EncryptionInfo(boolean enabled, Set<Permission> permissions) {
    public EncryptionInfo {
        EnumSet<Permission> copy = EnumSet.noneOf(Permission.class);
        copy.addAll(permissions);
        permissions = Collections.unmodifiableSet(copy);
    }
}
