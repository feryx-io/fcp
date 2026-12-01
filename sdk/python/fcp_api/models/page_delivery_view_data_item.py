from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.delivery_kind import DeliveryKind
from ..models.delivery_status import DeliveryStatus
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageDeliveryViewDataItem")



@_attrs_define
class PageDeliveryViewDataItem:
    """ An email as the API shows it.

        Attributes:
            id (str): `email-<n>`.
            kind (DeliveryKind): What an email was for.
            to (str):
            subject (str):
            status (DeliveryStatus): Where an email is.
            attempts (int):
            awaiting_transcription (bool): Waiting for the message's transcription.
            created_at (str):
            tenant_id (None | str | Unset): `null` for the platform's own mail.
            reference (None | str | Unset): What it is about: the voicemail message's id.
            error (None | str | Unset): What the last attempt was told.
            next_attempt_at (None | str | Unset): When it is tried next, while it is pending or retrying.
            sent_at (None | str | Unset):
     """

    id: str
    kind: DeliveryKind
    to: str
    subject: str
    status: DeliveryStatus
    attempts: int
    awaiting_transcription: bool
    created_at: str
    tenant_id: None | str | Unset = UNSET
    reference: None | str | Unset = UNSET
    error: None | str | Unset = UNSET
    next_attempt_at: None | str | Unset = UNSET
    sent_at: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        kind = self.kind.value

        to = self.to

        subject = self.subject

        status = self.status.value

        attempts = self.attempts

        awaiting_transcription = self.awaiting_transcription

        created_at = self.created_at

        tenant_id: None | str | Unset
        if isinstance(self.tenant_id, Unset):
            tenant_id = UNSET
        else:
            tenant_id = self.tenant_id

        reference: None | str | Unset
        if isinstance(self.reference, Unset):
            reference = UNSET
        else:
            reference = self.reference

        error: None | str | Unset
        if isinstance(self.error, Unset):
            error = UNSET
        else:
            error = self.error

        next_attempt_at: None | str | Unset
        if isinstance(self.next_attempt_at, Unset):
            next_attempt_at = UNSET
        else:
            next_attempt_at = self.next_attempt_at

        sent_at: None | str | Unset
        if isinstance(self.sent_at, Unset):
            sent_at = UNSET
        else:
            sent_at = self.sent_at


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "kind": kind,
            "to": to,
            "subject": subject,
            "status": status,
            "attempts": attempts,
            "awaiting_transcription": awaiting_transcription,
            "created_at": created_at,
        })
        if tenant_id is not UNSET:
            field_dict["tenant_id"] = tenant_id
        if reference is not UNSET:
            field_dict["reference"] = reference
        if error is not UNSET:
            field_dict["error"] = error
        if next_attempt_at is not UNSET:
            field_dict["next_attempt_at"] = next_attempt_at
        if sent_at is not UNSET:
            field_dict["sent_at"] = sent_at

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        kind = DeliveryKind(d.pop("kind"))




        to = d.pop("to")

        subject = d.pop("subject")

        status = DeliveryStatus(d.pop("status"))




        attempts = d.pop("attempts")

        awaiting_transcription = d.pop("awaiting_transcription")

        created_at = d.pop("created_at")

        def _parse_tenant_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        tenant_id = _parse_tenant_id(d.pop("tenant_id", UNSET))


        def _parse_reference(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reference = _parse_reference(d.pop("reference", UNSET))


        def _parse_error(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        error = _parse_error(d.pop("error", UNSET))


        def _parse_next_attempt_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        next_attempt_at = _parse_next_attempt_at(d.pop("next_attempt_at", UNSET))


        def _parse_sent_at(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        sent_at = _parse_sent_at(d.pop("sent_at", UNSET))


        page_delivery_view_data_item = cls(
            id=id,
            kind=kind,
            to=to,
            subject=subject,
            status=status,
            attempts=attempts,
            awaiting_transcription=awaiting_transcription,
            created_at=created_at,
            tenant_id=tenant_id,
            reference=reference,
            error=error,
            next_attempt_at=next_attempt_at,
            sent_at=sent_at,
        )


        page_delivery_view_data_item.additional_properties = d
        return page_delivery_view_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
