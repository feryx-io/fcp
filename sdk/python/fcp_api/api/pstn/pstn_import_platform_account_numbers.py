from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.import_numbers import ImportNumbers
from ...models.page_phone_number_response import PagePhoneNumberResponse
from typing import cast



def _get_kwargs(
    id: str,
    *,
    body: ImportNumbers,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/pstn/accounts/{id}/numbers/import".format(id=quote(str(id), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | PagePhoneNumberResponse:
    if response.status_code == 201:
        response_201 = PagePhoneNumberResponse.from_dict(response.json())



        return response_201

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | PagePhoneNumberResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: ImportNumbers,

) -> Response[ErrorResponse | PagePhoneNumberResponse]:
    """ POST /system/pstn/accounts/{id}/numbers/import — bring numbers the
    platform account holds into the tenants named, on its connection.

    Args:
        id (str):
        body (ImportNumbers): An import.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PagePhoneNumberResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: ImportNumbers,

) -> ErrorResponse | PagePhoneNumberResponse | None:
    """ POST /system/pstn/accounts/{id}/numbers/import — bring numbers the
    platform account holds into the tenants named, on its connection.

    Args:
        id (str):
        body (ImportNumbers): An import.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PagePhoneNumberResponse
     """


    return sync_detailed(
        id=id,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: ImportNumbers,

) -> Response[ErrorResponse | PagePhoneNumberResponse]:
    """ POST /system/pstn/accounts/{id}/numbers/import — bring numbers the
    platform account holds into the tenants named, on its connection.

    Args:
        id (str):
        body (ImportNumbers): An import.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | PagePhoneNumberResponse]
     """


    kwargs = _get_kwargs(
        id=id,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    id: str,
    *,
    client: AuthenticatedClient | Client,
    body: ImportNumbers,

) -> ErrorResponse | PagePhoneNumberResponse | None:
    """ POST /system/pstn/accounts/{id}/numbers/import — bring numbers the
    platform account holds into the tenants named, on its connection.

    Args:
        id (str):
        body (ImportNumbers): An import.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | PagePhoneNumberResponse
     """


    return (await asyncio_detailed(
        id=id,
client=client,
body=body,

    )).parsed
